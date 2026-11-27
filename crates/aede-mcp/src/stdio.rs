//! A broken response pipe retires the connection even if its input remains open.
use rmcp::{
    RoleServer,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::{Transport, async_rw::AsyncRwTransport},
};
use tokio::sync::watch;

pub(crate) struct Stdio {
    inner: AsyncRwTransport<RoleServer, tokio::io::Stdin, tokio::io::Stdout>,
    failure: watch::Sender<bool>,
    failed: watch::Receiver<bool>,
}

pub(crate) fn transport() -> Stdio {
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
        async move {
            let result = send.await;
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
        self.inner.close().await
    }
}
