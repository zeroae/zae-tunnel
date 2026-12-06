//! The program, run as a process of its own.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
};

struct Program {
    child: Child,
    /// Each line it printed at its start: a service and the address it took.
    printed: Vec<(String, SocketAddr)>,
}

impl Program {
    fn start(arguments: &[&str]) -> Program {
        let mut child = Command::new(env!("CARGO_BIN_EXE_zae-tunnel-test-app"))
            .args(arguments)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut program = Program {
            child,
            printed: Vec::new(),
        };
        program.printed = lines
            .take(4)
            .map(|line| {
                let line = line.unwrap();
                let (service, address) = line.split_once(' ').unwrap();
                (service.to_owned(), address.parse().unwrap())
            })
            .collect();
        program
    }

    fn services(&self) -> Vec<&str> {
        let services = self.printed.iter();
        services.map(|(service, _)| service.as_str()).collect()
    }

    /// Sends a request to the service and returns everything it answers.
    fn ask(&self, service: &str, request: &str) -> String {
        let printed = self.printed.iter().find(|(name, _)| name == service);
        let mut stream = TcpStream::connect(printed.unwrap().1).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        if service == "echo" {
            stream.shutdown(Shutdown::Write).unwrap();
        }
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn it_prints_the_loopback_ports_the_system_picked_and_each_is_its_service() {
    let program = Program::start(&[]);

    assert_eq!(program.services(), ["echo", "source", "sink", "http"]);
    for (service, address) in &program.printed {
        assert_eq!(address.ip(), Ipv4Addr::LOCALHOST, "{service}");
        assert_ne!(address.port(), 0, "{service}");
    }
    assert_eq!(program.ask("echo", "hello"), "hello");
    assert_eq!(program.ask("source", "8\n"), "\0\0\0\0\0\0\0\0");
    assert_eq!(
        program.ask("sink", "3\nabc"),
        "3 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
    );
    let response = program.ask(
        "http",
        "POST /sink HTTP/1.1\r\nHost: device\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
    );
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
}

#[test]
fn it_takes_the_ports_its_caller_names() {
    // Another process may take a port between its release and the program's
    // start, so try again with fresh ones.
    for _ in 0..10 {
        // Held together, so that the four differ.
        let free = [(); 4].map(|()| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
        let free = free.map(|listener| listener.local_addr().unwrap());
        let [echo, source, sink, http] = free.map(|address| address.port().to_string());

        let program = Program::start(&[
            "--http", &http, "--sink", &sink, "--source", &source, "--echo", &echo,
        ]);

        if program.printed.len() == 4 {
            assert_eq!(program.services(), ["echo", "source", "sink", "http"]);
            let taken: Vec<_> = program
                .printed
                .iter()
                .map(|(_, address)| *address)
                .collect();
            assert_eq!(taken, free);
            return;
        }
    }
    panic!("it never took the ports it was given");
}

#[test]
fn it_refuses_arguments_it_does_not_know() {
    for arguments in [&["--ehco", "9000"][..], &["--echo", "high"], &["--echo"]] {
        let program = Command::new(env!("CARGO_BIN_EXE_zae-tunnel-test-app"))
            .args(arguments)
            .output()
            .unwrap();

        assert_eq!(program.status.code(), Some(2), "{arguments:?}");
        let error = String::from_utf8(program.stderr).unwrap();
        assert!(error.contains("--echo PORT"), "{error}");
    }
}
