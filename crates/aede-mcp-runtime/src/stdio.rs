//! A broken response pipe retires the connection even if its input remains open.
use rmcp::{
    RoleServer,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::{Transport, async_rw::AsyncRwTransport},
};
use tokio::sync::watch;

pub struct Stdio {
    inner: AsyncRwTransport<RoleServer, tokio::io::Stdin, tokio::io::Stdout>,
    failure: watch::Sender<bool>,
    failed: watch::Receiver<bool>,
}

pub fn transport() -> Stdio {
    let (input, output) = rmcp::transport::stdio();
    let (failure, failed) = watch::channel(false);
    Stdio {
        inner: AsyncRwTransport::new_server(input, output),
        failure,
        failed,
    }
}

impl Transport<RoleServer> for Stdio {
    type Error = std::io::Error;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleServer>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let send = self.inner.send(item);
        let failure = self.failure.clone();
        let mut closed = self.failed.clone();
        async move {
            let result = tokio::select! {
                biased;
                _ = closed.wait_for(|done| *done) => {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                result = send => result,
            };
            // The SDK reports send failures to the request, but keeps reading stdin.
            // With no response channel that connection can no longer own CLI work.
            if result.is_err() {
                failure.send_replace(true);
            }
            result
        }
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleServer>> {
        if *self.failed.borrow() {
            return None;
        }
        tokio::select! {
            biased;
            _ = self.failed.changed() => None,
            message = self.inner.receive() => message,
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        // The SDK has finished draining replies. A full, unread pipe can
        // still hold the async writer lock that inner.close() needs.
        self.failure.send_replace(true);
        self.inner.close().await
    }
}
