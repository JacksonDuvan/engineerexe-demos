//! The event loop: one thread, non-blocking sockets, level-triggered epoll.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, RawFd};

use crate::aof::Aof;
use crate::command;
use crate::db::Db;
use crate::epoll::{self, Epoll, READABLE, WRITABLE};
use crate::resp::{RequestBuffer, release_if_idle};

/// Most bytes read from a connection per ready event.
const READ_SIZE: usize = 64 * 1024;
const BACKLOG: i32 = 1024;

pub struct Server {
    listener: TcpListener,
    epoll: Epoll,
    /// Indexed by file descriptor.
    connections: Vec<Option<Connection>>,
    db: Db,
    aof: Option<Aof>,
}

impl Server {
    pub fn bind(address: &str, db: Db, aof: Option<Aof>) -> io::Result<Self> {
        epoll::raise_open_file_limit()?;
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        epoll::set_backlog(&listener, BACKLOG)?;
        let epoll = Epoll::new()?;
        epoll.add(listener.as_raw_fd(), READABLE)?;
        Ok(Self { listener, epoll, connections: Vec::new(), db, aof })
    }

    /// Serves until an error makes it impossible to go on, such as failing to write the append-only file.
    pub fn run(&mut self) -> io::Result<()> {
        let mut scratch = vec![0; READ_SIZE];
        let mut ready = Vec::new();
        loop {
            let timeout = self.aof.as_ref().and_then(Aof::time_to_sync);
            ready.extend(self.epoll.wait(timeout)?);

            for &(fd, events) in &ready {
                if fd == self.listener.as_raw_fd() {
                    self.accept_all();
                } else if events != WRITABLE
                    && let Some(connection) = connection_at(&mut self.connections, fd)
                {
                    connection.receive(&mut scratch, &mut self.db);
                }
            }
            if let Some(aof) = &mut self.aof {
                aof.append(&mut self.db.journal.buffer)?;
            }
            // Connections are closed only here, so a descriptor means the same connection during the whole turn.
            for (fd, _) in ready.drain(..) {
                self.send_replies(fd);
            }
            if let Some(aof) = &mut self.aof {
                aof.sync_if_due()?;
            }
        }
    }

    fn accept_all(&mut self) {
        loop {
            match self.listener.accept() {
                // A client that is already gone is not a problem of the server.
                Ok((stream, _)) => drop(self.register(stream)),
                Err(error) if matches!(error.kind(), ErrorKind::Interrupted | ErrorKind::ConnectionAborted) => {}
                // Nothing left to accept, or no descriptors left: epoll reports the listener again if needed.
                Err(_) => return,
            }
        }
    }

    fn register(&mut self, stream: TcpStream) -> io::Result<()> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        let fd = stream.as_raw_fd();
        self.epoll.add(fd, READABLE)?;
        let index = fd as usize;
        if index >= self.connections.len() {
            self.connections.resize_with(index + 1, || None);
        }
        self.connections[index] = Some(Connection::new(stream));
        Ok(())
    }

    fn send_replies(&mut self, fd: RawFd) {
        let Some(connection) = connection_at(&mut self.connections, fd) else {
            return;
        };
        let keep = match connection.send() {
            Ok(Some(interest)) if interest == connection.interest => true,
            Ok(Some(interest)) => {
                connection.interest = interest;
                self.epoll.modify(fd, interest).is_ok()
            }
            Ok(None) | Err(_) => false,
        };
        if !keep {
            // Closing the socket also removes it from epoll.
            self.connections[fd as usize] = None;
        }
    }
}

fn connection_at(connections: &mut [Option<Connection>], fd: RawFd) -> Option<&mut Connection> {
    connections.get_mut(fd as usize)?.as_mut()
}

struct Connection {
    stream: TcpStream,
    input: RequestBuffer,
    output: Vec<u8>,
    /// Bytes of `output` that were already sent.
    sent: usize,
    /// The events that epoll watches for this connection.
    interest: u32,
    /// No more input is read; the connection ends once its output is sent.
    closing: bool,
}

impl Connection {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            input: RequestBuffer::default(),
            output: Vec::new(),
            sent: 0,
            interest: READABLE,
            closing: false,
        }
    }

    /// Reads once and runs every complete request, leaving the replies in `output`.
    fn receive(&mut self, scratch: &mut [u8], db: &mut Db) {
        if self.closing {
            return;
        }
        match self.stream.read(scratch) {
            // The client may have closed only its sending side, so it still gets the replies that are left.
            Ok(0) => self.closing = true,
            Ok(n) => {
                self.input.extend(&scratch[..n]);
                self.execute_requests(db);
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => {
                self.closing = true;
                self.output.clear();
                self.sent = 0;
            }
        }
    }

    fn execute_requests(&mut self, db: &mut Db) {
        db.refresh_clock();
        loop {
            match self.input.next_request() {
                Ok(Some(request)) => command::execute(db, request, &mut self.output),
                Ok(None) => return self.input.compact(),
                Err(error) => {
                    error.write_to(&mut self.output);
                    self.closing = true;
                    return;
                }
            }
        }
    }

    /// Sends as much output as the socket takes. Returns the events to wait for, or `None` if the connection is over.
    fn send(&mut self) -> io::Result<Option<u32>> {
        while self.sent < self.output.len() {
            match self.stream.write(&self.output[self.sent..]) {
                Ok(n) => self.sent += n,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    return Ok(Some(if self.closing { WRITABLE } else { READABLE | WRITABLE }));
                }
                Err(error) => return Err(error),
            }
        }
        self.output.clear();
        self.sent = 0;
        release_if_idle(&mut self.output);
        Ok((!self.closing).then_some(READABLE))
    }
}
