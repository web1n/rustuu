async fn call<T>(
    name: &'static str,
    future: impl Future<Output = Result<T, EngineError>>,
) -> Result<T, String> {
    let started_at = Instant::now();
    if name == "snapshot" {
        tracing::trace!(method = name, "Calling engine IPC method");
    } else {
        tracing::debug!(method = name, "Calling engine IPC method");
    }
    let result = timeout(REQUEST_TIMEOUT, future).await;
    match result {
        Ok(Ok(value)) => {
            if name == "snapshot" {
                tracing::trace!(
                    method = name,
                    elapsed_ms = elapsed_ms(started_at),
                    "Engine IPC call completed"
                );
            } else {
                tracing::debug!(
                    method = name,
                    elapsed_ms = elapsed_ms(started_at),
                    "Engine IPC call completed"
                );
            }
            Ok(value)
        }
        Ok(Err(error)) => {
            tracing::warn!(method = name, elapsed_ms = elapsed_ms(started_at), %error, "Engine IPC call failed");
            Err(error.to_string())
        }
        Err(_) => {
            let message = "engine request timed out".to_string();
            tracing::warn!(method = name, elapsed_ms = elapsed_ms(started_at), %message, "Engine IPC call timed out");
            Err(message)
        }
    }
}

fn elapsed_ms(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}
