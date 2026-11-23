use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::mpsc::Receiver;
use tokio::sync::Notify;
use tokio_util::sync::PollSender;

use super::TCP_CHANNEL_CHUNK_SIZE;

pub struct TcpStream {
    pub(super) incoming: Receiver<Vec<u8>>,
    pub(super) read_buffer: Vec<u8>,
    pub(super) read_offset: usize,
    pub(super) outgoing: Option<PollSender<Vec<u8>>>,
    pub(super) progress: Arc<WriteProgress>,
    pub(super) cancelled: Arc<AtomicBool>,
    pub(super) notify: Arc<Notify>,
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        if self.outgoing.is_some() {
            self.cancelled.store(true, Ordering::Release);
        }
        self.notify.notify_one();
    }
}

impl AsyncRead for TcpStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.read_offset < self.read_buffer.len() {
            let count = (self.read_buffer.len() - self.read_offset).min(buffer.remaining());
            buffer.put_slice(&self.read_buffer[self.read_offset..self.read_offset + count]);
            self.read_offset += count;
            if self.read_offset == self.read_buffer.len() {
                self.read_buffer.clear();
                self.read_offset = 0;
            }
            self.notify.notify_one();
            return Poll::Ready(Ok(()));
        }

        match self.incoming.poll_recv(cx) {
            Poll::Ready(Some(bytes)) => {
                self.read_buffer = bytes;
                let count = self.read_buffer.len().min(buffer.remaining());
                buffer.put_slice(&self.read_buffer[..count]);
                self.read_offset = count;
                if count == self.read_buffer.len() {
                    self.read_buffer.clear();
                    self.read_offset = 0;
                }
                self.notify.notify_one();
                Poll::Ready(Ok(()))
            }
            Poll::Ready(None) => Poll::Ready(Ok(())),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncWrite for TcpStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<Result<usize, io::Error>> {
        let Some(outgoing) = self.outgoing.as_mut() else {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        };
        let count = buffer.len().min(TCP_CHANNEL_CHUNK_SIZE);
        match outgoing.poll_reserve(cx) {
            Poll::Ready(Ok(())) => {
                if outgoing.send_item(buffer[..count].to_vec()).is_err() {
                    return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
                }
                self.progress
                    .submitted
                    .fetch_add(count as u64, Ordering::Relaxed);
                self.notify.notify_one();
                Poll::Ready(Ok(count))
            }
            Poll::Ready(Err(_)) => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
            Poll::Pending => Poll::Pending,
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), io::Error>> {
        let submitted = self.progress.submitted.load(Ordering::Acquire);
        if self.progress.written.load(Ordering::Acquire) >= submitted {
            return Poll::Ready(Ok(()));
        }
        self.progress.set_waker(cx.waker());
        if self.progress.written.load(Ordering::Acquire) >= submitted {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), io::Error>> {
        if self.outgoing.is_none() {
            return Poll::Ready(Ok(()));
        }
        match self.as_mut().poll_flush(cx) {
            Poll::Ready(Ok(())) => {
                self.outgoing.take();
                self.notify.notify_one();
                Poll::Ready(Ok(()))
            }
            result => result,
        }
    }
}

#[derive(Default)]
pub(super) struct WriteProgress {
    pub(super) submitted: AtomicU64,
    pub(super) written: AtomicU64,
    pub(super) waker: Mutex<Option<Waker>>,
}

impl WriteProgress {
    pub(super) fn set_waker(&self, waker: &Waker) {
        let mut registered = self.waker.lock().unwrap();
        if registered
            .as_ref()
            .is_none_or(|registered| !registered.will_wake(waker))
        {
            *registered = Some(waker.clone());
        }
    }

    pub(super) fn mark_written(&self, count: u64) {
        let written = self.written.fetch_add(count, Ordering::AcqRel) + count;
        if written >= self.submitted.load(Ordering::Acquire) {
            if let Some(waker) = self.waker.lock().unwrap().take() {
                waker.wake();
            }
        }
    }
}
