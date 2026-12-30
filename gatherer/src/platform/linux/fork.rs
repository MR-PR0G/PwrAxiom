/* sys_info_v2/gatherer/src/platform/linux/fork.rs
 *
 * This file was originally part of the LACT project (https://github.com/ilya-zlobintsev/LACT)
 *
 * Copyright (c) 2023 Ilya Zlobintsev
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 *
 * SPDX-License-Identifier: MIT
 */

use std::{
    fmt::Debug,
    io::{BufReader, Read, Write},
    mem::size_of,
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Context};
use nix::{
    sys::wait::{waitpid, WaitPidFlag, WaitStatus},
    unistd::{fork, ForkResult, Pid},
};
use serde::{de::DeserializeOwned, Serialize};

use crate::debug;

const CHILD_WAIT_TIMEOUT: Duration = Duration::from_secs(10);
const CHILD_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Waits for a forked child up to `timeout` using `WNOHANG`.
/// If the child does not exit in time, escalates to `SIGKILL` and reaps it
/// so neither hung children nor zombie processes are ever left behind.
fn reap_child(child: Pid, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        match waitpid(child, Some(WaitPidFlag::WNOHANG)) {
            Ok(WaitStatus::StillAlive) => {
                if Instant::now() >= deadline {
                    debug!(
                        "Gatherer::Fork",
                        "Child {child} timed out; sending SIGKILL and reaping"
                    );
                    unsafe {
                        libc::kill(child.as_raw(), libc::SIGKILL);
                    }
                    let _ = waitpid(child, None);
                    break;
                }
                std::thread::sleep(CHILD_POLL_INTERVAL);
            }
            Ok(_) | Err(_) => break,
        }
    }
}

pub unsafe fn run_forked<T, F>(f: F) -> anyhow::Result<T>
where
    T: Serialize + DeserializeOwned + Debug,
    F: FnOnce() -> Result<T, String>,
{
    let (rx, mut tx) = UnixStream::pair()?;
    rx.set_read_timeout(Some(Duration::from_secs(2)))?;
    tx.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut rx = BufReader::new(rx);

    match fork()? {
        ForkResult::Parent { child } => {
            debug!("Gatherer::Fork", "Waiting for message from child");

            let read_result = (|| -> anyhow::Result<Vec<u8>> {
                let mut size_buf = [0u8; size_of::<usize>()];
                rx.read_exact(&mut size_buf)?;
                let size = usize::from_ne_bytes(size_buf);

                let mut data_buf = vec![0u8; size];
                rx.read_exact(&mut data_buf)?;
                Ok(data_buf)
            })();

            // Always reap the child, even when reading from the socket fails or times out.
            let wait_timeout = if read_result.is_ok() {
                CHILD_WAIT_TIMEOUT
            } else {
                Duration::from_millis(200)
            };
            reap_child(child, wait_timeout);

            let data_buf = read_result?;

            debug!(
                "Gatherer::Fork",
                "Received {} data bytes from child",
                data_buf.len()
            );

            let data: Result<T, String> = bincode::deserialize(&data_buf)
                .context("Could not deserialize response from child")?;

            data.map_err(|err| anyhow!("{err}"))
        }
        ForkResult::Child => {
            let response = f();

            let send_result = (|| {
                let data = bincode::serialize(&response)?;
                tx.write_all(&data.len().to_ne_bytes())?;
                tx.write_all(&data)?;
                let _ = tx.flush();
                Ok::<_, anyhow::Error>(())
            })();

            let exit_code = match send_result {
                Ok(()) => 0,
                Err(_) => 1,
            };
            // Drop socket without running atexit/libc destructors that can deadlock
            // on mutexes inherited from GTK/Vulkan/OpenGL threads.
            drop(tx);
            libc::_exit(exit_code);
        }
    }
}
