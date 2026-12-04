//! A stream that a connection to an app is carried over.

use std::io;

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};

use crate::driver::{Stream, StreamError};

/// What is read of a connection at once.
const PIECE: usize = 16 * 1024;

/// Carries a connection over a stream until both ways are done. What becomes of one end
/// becomes of the other: where one breaks off, the other is reset. What came in before
/// the stream's session was over still goes to the connection.
pub async fn carry(stream: &Stream, connection: TcpStream) -> io::Result<()> {
    let mut local = Local::new(connection);
    let (reader, writer) = local.connection.split();
    let inward = copy(stream, writer);
    let outward = async {
        let copied = tokio::select! {
            copied = copy(reader, stream) => copied,
            error = stream.broken() => Err(error.into()),
        };
        match copied {
            // It may be that not all that came in is read.
            Err(error) if matches!(StreamError::of(&error), Some(StreamError::Lost(_))) => {
                Ok(Err(error))
            }
            Err(error) => Err(error),
            Ok(()) => Ok(Ok(())),
        }
    };
    let carried = tokio::try_join!(inward, outward).and_then(|((), outward)| outward);
    local.whole = carried.is_ok();
    carried.inspect_err(|_| stream.reset())
}

/// Copies one way to its end, and ends the other there.
pub(crate) async fn copy(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    let mut buffer = vec![0; PIECE];
    loop {
        match from.read(&mut buffer).await? {
            0 => return to.shutdown().await,
            count => to.write_all(&buffer[..count]).await?,
        }
    }
}

/// A connection to an app.
pub(crate) struct Local {
    pub connection: TcpStream,
    /// Both ways of it came to their ends.
    pub whole: bool,
}

impl Local {
    pub fn new(connection: TcpStream) -> Local {
        // An app's small messages wait for nothing.
        let _ = connection.set_nodelay(true);
        Local {
            connection,
            whole: false,
        }
    }
}

impl Drop for Local {
    /// An app is not to take what was cut short for all of it.
    fn drop(&mut self) {
        if !self.whole {
            let _ = self.connection.set_zero_linger();
        }
    }
}
