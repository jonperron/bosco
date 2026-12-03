//! Log levels as the Nest API sets them (`logger: ['error', 'warn', 'log']`): error, warn and
//! info (Nest's `log`) on; debug and trace (Nest's `debug` and `verbose`) off. Fixed, like Nest:
//! no variable changes them.

use std::io::IsTerminal;

use tracing::Subscriber;
use tracing_subscriber::filter::LevelFilter;

/// The most verbose level written.
pub const MAX_LEVEL: LevelFilter = LevelFilter::INFO;

/// The subscriber every log line goes through.
pub fn subscriber() -> impl Subscriber + Send + Sync {
    tracing_subscriber::fmt()
        .with_max_level(MAX_LEVEL)
        // Colours only on a terminal: `docker logs` and files get plain text.
        .with_ansi(std::io::stdout().is_terminal())
        .finish()
}

/// Installs the subscriber for the process; a second call keeps the first one.
pub fn init_logging() {
    if tracing::subscriber::set_global_default(subscriber()).is_err() {
        tracing::warn!("a log subscriber was already installed");
    }
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    #[test]
    fn error_warn_and_info_stay_on_so_the_startup_line_prints() {
        tracing::subscriber::with_default(super::subscriber(), || {
            assert!(tracing::enabled!(Level::ERROR), "error");
            assert!(tracing::enabled!(Level::WARN), "warn");
            assert!(tracing::enabled!(Level::INFO), "info (Nest log)");
        });
    }

    #[test]
    fn debug_and_trace_stay_off() {
        tracing::subscriber::with_default(super::subscriber(), || {
            assert!(!tracing::enabled!(Level::DEBUG), "debug");
            assert!(!tracing::enabled!(Level::TRACE), "trace (Nest verbose)");
        });
    }
}
