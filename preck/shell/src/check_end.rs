// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How the small servers of the window's checks end a connection (issue #1355).
//!
//! A server that drops a connection outright leaves it to the system how to close it, and with
//! bytes of the other side still unread the close is a reset: the other side may then lose the
//! answer. So each server says first that it has no more to send, and closes only when the other
//! side has closed, having read whatever still came.

use std::io;
use std::net::{Shutdown, TcpStream};
use std::time::Duration;

/// How long a server waits for the other side to close, from the last byte that came.
const WAIT: Duration = Duration::from_secs(10);

/// Lets `answer` answer on the connection, then ends it. The connection is ended however
/// `answer` returns.
pub(crate) fn answer_and_end(
    mut stream: TcpStream,
    answer: impl FnOnce(&mut TcpStream),
) -> io::Result<()> {
    answer(&mut stream);
    stream.shutdown(Shutdown::Write)?;
    stream.set_read_timeout(Some(WAIT))?;
    io::copy(&mut stream, &mut io::sink())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn bytes_that_the_server_did_not_read_do_not_cut_its_answer() {
        const HEAD: &[u8] = b"GET / HTTP/1.1\r\n\r\n";
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("the address");
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("a connection");
            answer_and_end(stream, |stream| {
                // The head and no more, so that the rest is still unread at the end.
                stream.read_exact(&mut [0; HEAD.len()]).expect("the head");
                stream.write_all(b"the answer").expect("sent");
            })
        });

        let mut stream = TcpStream::connect(address).expect("connected");
        // Shorter than the server's wait: the end of the answer must not need it.
        stream
            .set_read_timeout(Some(WAIT / 2))
            .expect("a time limit");
        let mut request = HEAD.to_vec();
        request.extend_from_slice(&[b'x'; 4096]);
        stream.write_all(&request).expect("sent");
        let mut answer = String::new();
        stream
            .read_to_string(&mut answer)
            .expect("the whole answer, then its end");
        assert_eq!(answer, "the answer");

        // The server has not closed yet: it takes what still comes, until this side closes.
        thread::sleep(Duration::from_millis(200));
        assert!(!server.is_finished(), "closed before the other side did");
        stream.write_all(b"more").expect("sent after the answer");
        stream.shutdown(Shutdown::Write).expect("closed");
        server.join().expect("the server").expect("a clean end");
    }
}
