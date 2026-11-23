use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;

use smoltcp::iface::{SocketHandle, SocketSet};
use smoltcp::socket::tcp::{Socket as TcpSocket, State as TcpState};
use tokio::sync::mpsc::{self, Sender};

use super::super::stream::TcpStream;
use super::super::TCP_CHANNEL_CHUNK_SIZE;
use super::TcpConnection;

pub(super) fn poll_connections(
    sockets: &mut SocketSet<'_>,
    connections: &mut HashMap<SocketHandle, TcpConnection>,
    accepted: &Sender<(TcpStream, SocketAddr, SocketAddr)>,
) {
    for (handle, connection) in connections.iter_mut() {
        let socket = sockets.get_mut::<TcpSocket>(*handle);
        poll_connection(socket, connection, accepted);
    }
}

fn poll_connection(
    socket: &mut TcpSocket<'_>,
    connection: &mut TcpConnection,
    accepted: &Sender<(TcpStream, SocketAddr, SocketAddr)>,
) {
    if connection.cancelled.load(Ordering::Acquire) {
        socket.abort();
    }

    poll_outgoing(socket, connection);
    poll_incoming(socket, connection);

    let state = socket.state();
    accept_established_connection(state, connection, accepted);
    close_incoming_after_peer_shutdown(state, connection);
}

fn poll_outgoing(socket: &mut TcpSocket<'_>, connection: &mut TcpConnection) {
    load_pending_write(connection);
    while socket.can_send() {
        let Some((bytes, offset)) = connection.pending_write.as_mut() else {
            break;
        };
        match socket.send_slice(&bytes[*offset..]) {
            Ok(0) => break,
            Ok(count) => {
                *offset += count;
                connection.progress.mark_written(count as u64);
                if *offset == bytes.len() {
                    connection.pending_write = None;
                    load_pending_write(connection);
                }
            }
            Err(_) => {
                socket.abort();
                break;
            }
        }
    }

    if connection.pending_write.is_none()
        && connection.outgoing.is_closed()
        && !connection.send_closed
    {
        socket.close();
        connection.send_closed = true;
    }
}

fn load_pending_write(connection: &mut TcpConnection) {
    if connection.pending_write.is_none() {
        if let Ok(bytes) = connection.outgoing.try_recv() {
            connection.pending_write = Some((bytes, 0));
        }
    }
}

fn poll_incoming(socket: &mut TcpSocket<'_>, connection: &mut TcpConnection) {
    if connection
        .incoming
        .as_ref()
        .is_some_and(|incoming| incoming.is_closed())
    {
        socket.abort();
    }
    let Some(incoming) = connection.incoming.as_ref() else {
        return;
    };
    while socket.can_recv() && incoming.capacity() > 0 {
        let mut bytes = vec![0; TCP_CHANNEL_CHUNK_SIZE];
        let count = match socket.recv_slice(&mut bytes) {
            Ok(count) => count,
            Err(_) => break,
        };
        if count == 0 {
            break;
        }
        bytes.truncate(count);
        if incoming.try_send(bytes).is_err() {
            break;
        }
    }
}

fn accept_established_connection(
    state: TcpState,
    connection: &mut TcpConnection,
    accepted: &Sender<(TcpStream, SocketAddr, SocketAddr)>,
) {
    if state != TcpState::Established || connection.accepted {
        return;
    }
    let Some(stream) = connection.pending_stream.take() else {
        return;
    };
    let flow = connection.flow;
    match accepted.try_send((stream, flow.source, flow.destination)) {
        Ok(()) => connection.accepted = true,
        Err(mpsc::error::TrySendError::Full((stream, _, _))) => {
            connection.pending_stream = Some(stream);
        }
        Err(mpsc::error::TrySendError::Closed((stream, _, _))) => drop(stream),
    }
}

fn close_incoming_after_peer_shutdown(state: TcpState, connection: &mut TcpConnection) {
    if matches!(
        state,
        TcpState::CloseWait
            | TcpState::LastAck
            | TcpState::Closing
            | TcpState::TimeWait
            | TcpState::Closed
    ) {
        connection.incoming.take();
    }
}
