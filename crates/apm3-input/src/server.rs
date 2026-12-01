//! TCP server the game payload connects to (127.0.0.1 only).
//!
//! The handshake is the one `payload-common` expects: on connect the server sends a
//! `Hello` and the current `Input` frame, then broadcasts every new frame.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use wal_protocol::{InputFrame, Message, VERSION};

#[derive(Clone)]
pub struct InputServer {
    clients: Arc<Mutex<Vec<TcpStream>>>,
    last: Arc<Mutex<InputFrame>>,
}

impl InputServer {
    /// Binds `127.0.0.1:<port>` and accepts payloads in the background.
    pub fn start(port: u16) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .with_context(|| format!("binding 127.0.0.1:{port} (is another launcher running?)"))?;
        let clients: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let last: Arc<Mutex<InputFrame>> = Arc::default();
        let (c, l) = (clients.clone(), last.clone());

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_nodelay(true);
                let mut writer = match stream.try_clone() {
                    Ok(w) => w,
                    Err(_) => continue,
                };
                let hello = Message::Hello {
                    version: VERSION,
                    name: "apm3".into(),
                }
                .encode();
                let frame = Message::Input(*l.lock().unwrap()).encode();
                if writer
                    .write_all(&hello)
                    .and_then(|_| writer.write_all(&frame))
                    .is_ok()
                {
                    c.lock().unwrap().push(writer);
                    let mut reader = stream;
                    std::thread::spawn(move || {
                        while Message::read_from(&mut reader).is_ok() {}
                        eprintln!("input: payload disconnected");
                    });
                }
            }
        });

        Ok(Self { clients, last })
    }

    /// Sends `frame` to every connected payload (and to the next one that connects).
    pub fn broadcast(&self, frame: &InputFrame) {
        *self.last.lock().unwrap() = *frame;
        let bytes = Message::Input(*frame).encode();
        self.clients
            .lock()
            .unwrap()
            .retain_mut(|c| c.write_all(&bytes).is_ok());
    }

    /// Number of connected payloads.
    pub fn clients(&self) -> usize {
        self.clients.lock().unwrap().len()
    }
}
