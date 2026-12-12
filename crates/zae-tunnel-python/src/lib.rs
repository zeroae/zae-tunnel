//! The Python package's native part, `zae_tunnel._native`: the Rust client, for asyncio.
//!
//! A Python program uses the package `zae_tunnel`, in `python/`, which makes asyncio's
//! streams of what this gives, and holds the exceptions that an [`Error`] becomes. Each
//! call that waits returns an awaitable, which runs on the runtime of
//! `pyo3_async_runtimes`, the client's Tokio runtime.

use std::{
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use pyo3::{exceptions::PyRuntimeError, prelude::*, types::PyBytes};
use pyo3_async_runtimes::{
    TaskLocals,
    tokio::{future_into_py, get_runtime},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf, split},
    sync::Mutex as AsyncMutex,
};
use zae_tunnel_client::{
    AccessToken, CONFIG_DIR, Error, ListenOptions, Refusal, configuration_folder,
};

/// The event loop that the app's token function runs on: that of the last call.
#[derive(Clone, Default)]
struct EventLoop(Arc<Mutex<Option<TaskLocals>>>);

impl EventLoop {
    fn get(&self) -> MutexGuard<'_, Option<TaskLocals>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the running loop as the one, and gives it.
    fn running(&self, py: Python<'_>) -> PyResult<TaskLocals> {
        let locals = TaskLocals::with_running_loop(py)?.copy_context(py)?;
        *self.get() = Some(locals.clone());
        Ok(locals)
    }
}

/// The exception of an error: the class of `zae_tunnel.errors` of its name, as
/// `SessionLost` is of "session lost".
fn exception<'py>(py: Python<'py>, error: &Error) -> PyResult<Bound<'py, PyAny>> {
    let errors = py.import("zae_tunnel.errors")?;
    let name = error.name();
    let class: String = name
        .split([' ', '-'])
        .map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(letters).collect::<String>()
        })
        .collect();
    let text = error.to_string();
    let reason = text.strip_prefix(&format!("{name}: ")).unwrap_or(&text);
    match error {
        Error::CapReached {
            reason,
            retry_after,
        } => errors
            .getattr("CapReached")?
            .call1((reason, retry_after.as_secs_f64())),
        _ if errors.hasattr(class.as_str())? => errors.getattr(class.as_str())?.call1((reason,)),
        // One that a later client has, and this package does not know.
        _ => {
            let exception = errors.getattr("Error")?.call1((reason,))?;
            exception.setattr("name", name)?;
            Ok(exception)
        }
    }
}

/// What a Python program is given in place of an error.
fn raised(error: Error) -> PyErr {
    Python::attach(|py| match exception(py, &error) {
        Ok(exception) => PyErr::from_value(exception),
        Err(failed) => failed,
    })
}

/// What a Python program is given in place of an error of a stream's, which is an
/// `OSError` where there is no name for it.
fn raised_io(error: io::Error) -> PyErr {
    match Error::of(&error) {
        Some(named) => raised(named.clone()),
        None => error.into(),
    }
}

/// The error of what an app's token function raised. One of ours keeps its name and
/// reason; anything else is "sign-in needed", with what was raised.
fn from_python(error: PyErr) -> Error {
    Python::attach(|py| {
        let value = error.value(py);
        let named = || -> PyResult<Option<Error>> {
            let errors = py.import("zae_tunnel.errors")?;
            if !value.is_instance(&errors.getattr("Error")?)? {
                return Ok(None);
            }
            let name: String = value.getattr("name")?.extract()?;
            let reason: String = value.getattr("reason")?.extract()?;
            Ok(Some(match name.as_str() {
                "sign-in needed" => Error::SignInNeeded(reason),
                "broker unreachable" => Error::BrokerUnreachable(reason),
                "sign-out incomplete" => Error::SignOutIncomplete(reason),
                "name taken" => Error::NameTaken(reason),
                "invalid name" => Error::InvalidName(reason),
                "busy" => Error::Busy(reason),
                "tunnel offline" => Error::TunnelOffline(reason),
                "no such service" => Error::NoSuchService(reason),
                "port unavailable" => Error::PortUnavailable(reason),
                "too many streams" => Error::TooManyStreams(reason),
                "session lost" => Error::SessionLost(reason),
                "cap reached" => {
                    let wait: f64 = value.getattr("retry_after")?.extract()?;
                    let retry_after = Duration::try_from_secs_f64(wait).unwrap_or_default();
                    Error::CapReached {
                        reason,
                        retry_after,
                    }
                }
                "refused" => {
                    // The refusal's name, before the words that one may have after it, as
                    // `protocol unsupported` has which end to update
                    // (`crates/zae-tunnel-client/src/error.rs`).
                    let refusal = reason.split_once(": ").map_or(&*reason, |(name, _)| name);
                    Error::Refused(match refusal {
                        "grant expired" => Refusal::GrantExpired,
                        "service unknown" => Refusal::ServiceUnknown,
                        "service not allowed" => Refusal::ServiceNotAllowed,
                        "protocol unsupported" => Refusal::ProtocolUnsupported,
                        _ => return Ok(None),
                    })
                }
                _ => return Ok(None),
            }))
        };
        named().ok().flatten().unwrap_or_else(|| {
            Error::SignInNeeded(format!("the access token function raised {error}"))
        })
    })
}

/// A person's client of one broker, as `zae_tunnel.Client` holds it.
#[pyclass(frozen, module = "zae_tunnel._native")]
struct Client {
    client: zae_tunnel_client::Client,
    event_loop: EventLoop,
}

#[pymethods]
impl Client {
    /// `access_token` is called with nothing, and returns an awaitable of the token.
    /// Its awaitable runs on the event loop of the client's last call.
    #[new]
    fn new(broker: &str, access_token: Py<PyAny>) -> PyResult<Client> {
        let event_loop = EventLoop::default();
        let function = Arc::new(access_token);
        let called = event_loop.clone();
        let token = move || {
            let (function, event_loop) = (function.clone(), called.clone());
            async move {
                let awaited = Python::attach(|py| {
                    let locals = event_loop.get().clone();
                    let locals = locals.ok_or_else(|| PyRuntimeError::new_err("no event loop"))?;
                    let awaitable = function.bind(py).call0()?;
                    pyo3_async_runtimes::into_future_with_locals(&locals, awaitable)
                });
                let token = awaited.map_err(from_python)?.await.map_err(from_python)?;
                let token = Python::attach(|py| token.extract::<String>(py).ok());
                let none = || Error::SignInNeeded("the access token function gave no text".into());
                token.map(AccessToken::new).ok_or_else(none)
            }
        };
        let _runtime = get_runtime().enter();
        let client = zae_tunnel_client::Client::new(broker, token).map_err(raised)?;
        Ok(Client { client, event_loop })
    }

    /// The broker's URL.
    #[getter]
    fn broker(&self) -> &str {
        self.client.broker()
    }

    fn connect<'py>(
        &self,
        py: Python<'py>,
        tunnel: String,
        service: String,
    ) -> PyResult<Bound<'py, PyAny>> {
        self.event_loop.running(py)?;
        let client = self.client.clone();
        future_into_py(py, async move {
            let stream = client.connect(&tunnel, &service).await.map_err(raised)?;
            let encryption = stream.encryption();
            let encryption = (encryption.protocol().to_owned(), encryption.is_hybrid());
            let (reader, writer) = split(stream);
            Ok(Stream {
                reader: Arc::new(AsyncMutex::new(Some(reader))),
                writer: Arc::new(AsyncMutex::new(Some(writer))),
                encryption,
            })
        })
    }

    /// `on_error` is called on the event loop with the exception that ended a
    /// connection.
    fn listen<'py>(
        &self,
        py: Python<'py>,
        tunnel: String,
        service: String,
        port: u16,
        on_error: Option<Py<PyAny>>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let locals = self.event_loop.running(py)?;
        let mut options = ListenOptions::default().port(port);
        if let Some(report) = on_error {
            let report = Arc::new(report);
            options = options.on_error(move |error| {
                let (report, locals) = (report.clone(), locals.clone());
                // Not where the connections are carried, which it would hold up.
                tokio::task::spawn_blocking(move || {
                    Python::attach(|py| {
                        let reported = exception(py, &error).and_then(|exception| {
                            let event_loop = locals.event_loop(py);
                            let report = report.bind(py);
                            event_loop.call_method1("call_soon_threadsafe", (report, exception))
                        });
                        // An event loop that is closed has nobody to tell.
                        drop(reported);
                    });
                });
            });
        }
        let client = self.client.clone();
        future_into_py(py, async move {
            let listener = client.listen(&tunnel, &service, options).await;
            let listener = listener.map_err(raised)?;
            Ok(Listener {
                address: listener.local_addr(),
                listener: Mutex::new(Some(listener)),
            })
        })
    }

    /// The person's tunnels, as JSON.
    fn tunnels<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.event_loop.running(py)?;
        let client = self.client.clone();
        future_into_py(py, async move {
            let tunnels = client.tunnels().await.map_err(raised)?;
            serde_json::to_string(&tunnels)
                .map_err(|error| PyRuntimeError::new_err(error.to_string()))
        })
    }

    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.event_loop.running(py)?;
        let client = self.client.clone();
        future_into_py(py, async move {
            client.close().await;
            Ok(())
        })
    }
}

/// One stream of bytes to an app on a device, in two halves, so that a read waits for no
/// write. Each is gone once the stream is closed.
#[pyclass(frozen, module = "zae_tunnel._native")]
struct Stream {
    reader: Arc<AsyncMutex<Option<ReadHalf<zae_tunnel_client::Stream>>>>,
    writer: Arc<AsyncMutex<Option<WriteHalf<zae_tunnel_client::Stream>>>>,
    /// Its session's encryption protocol, by name, and whether it has a hybrid key
    /// exchange, as `zae_tunnel.Encryption` holds them.
    encryption: (String, bool),
}

#[pymethods]
impl Stream {
    #[getter]
    fn encryption(&self) -> (String, bool) {
        self.encryption.clone()
    }

    /// Up to `most` bytes, and none at the end of the stream, or once it is closed.
    fn read<'py>(&self, py: Python<'py>, most: usize) -> PyResult<Bound<'py, PyAny>> {
        let reader = self.reader.clone();
        future_into_py(py, async move {
            let mut bytes = vec![0; most];
            let read = match &mut *reader.lock().await {
                Some(reader) => reader.read(&mut bytes).await.map_err(raised_io)?,
                None => 0,
            };
            bytes.truncate(read);
            Ok(Python::attach(|py| PyBytes::new(py, &bytes).unbind()))
        })
    }

    /// Sends all of `bytes`.
    fn write<'py>(&self, py: Python<'py>, bytes: &[u8]) -> PyResult<Bound<'py, PyAny>> {
        let (writer, bytes) = (self.writer.clone(), bytes.to_vec());
        future_into_py(py, async move {
            let mut writer = writer.lock().await;
            let writer = writer.as_mut().ok_or_else(closed)?;
            writer.write_all(&bytes).await.map_err(raised_io)?;
            writer.flush().await.map_err(raised_io)
        })
    }

    /// Ends this way of the stream, after what was written.
    fn shutdown<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let writer = self.writer.clone();
        future_into_py(py, async move {
            let mut writer = writer.lock().await;
            let writer = writer.as_mut().ok_or_else(closed)?;
            writer.shutdown().await.map_err(raised_io)
        })
    }

    /// Lets the stream go, once nothing reads it or writes to it. What was written still
    /// goes out.
    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let (reader, writer) = (self.reader.clone(), self.writer.clone());
        future_into_py(py, async move {
            let reader = reader.lock().await.take();
            let writer = writer.lock().await.take();
            drop((reader, writer));
            Ok(())
        })
    }
}

fn closed() -> PyErr {
    io::Error::new(io::ErrorKind::NotConnected, "the stream is closed").into()
}

/// A port of this machine that leads to a service, until it is closed.
#[pyclass(frozen, module = "zae_tunnel._native")]
struct Listener {
    address: SocketAddr,
    listener: Mutex<Option<zae_tunnel_client::Listener>>,
}

#[pymethods]
impl Listener {
    #[getter]
    fn host(&self) -> String {
        self.address.ip().to_string()
    }

    #[getter]
    fn port(&self) -> u16 {
        self.address.port()
    }

    /// Takes no more connections. What was connected goes on.
    fn close(&self) {
        let mut listener = self.listener.lock().unwrap_or_else(PoisonError::into_inner);
        drop(listener.take());
    }
}

/// Our own sign-in, as the command line keeps it, and as its client: the command line's
/// own client document, where the broker names no client id and its issuer takes client
/// documents (spec #360, decisions 51 and 56).
#[pyclass(frozen, module = "zae_tunnel._native")]
struct SignIn(zae_tunnel_client::SignIn);

#[pymethods]
impl SignIn {
    /// The sign-in to `broker` in the command line's configuration folder: `folder`, or
    /// where `zae-tunnel` finds it.
    #[new]
    #[pyo3(signature = (broker, folder = None))]
    fn new(broker: &str, folder: Option<PathBuf>) -> PyResult<SignIn> {
        let folder = match folder {
            Some(folder) => folder,
            None => configuration_folder().ok_or_else(|| {
                let unknown = format!("no configuration folder is known: set {CONFIG_DIR}");
                raised(Error::SignInNeeded(unknown))
            })?,
        };
        let _runtime = get_runtime().enter();
        let document = zae_tunnel_client::COMMAND_LINE_CLIENT_DOCUMENT;
        let kept = folder.join("sign-in");
        let sign_in = zae_tunnel_client::SignIn::with_client_document(broker, kept, document);
        Ok(SignIn(sign_in.map_err(raised)?))
    }

    fn access_token<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let sign_in = self.0.clone();
        future_into_py(py, async move {
            let token = sign_in.access_token().await.map_err(raised)?;
            Ok(token.secret().to_owned())
        })
    }
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Client>()?;
    module.add_class::<Stream>()?;
    module.add_class::<Listener>()?;
    module.add_class::<SignIn>()?;
    Ok(())
}
