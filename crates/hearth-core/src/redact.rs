//! Wrapper that keeps secrets out of logs: `Debug`/`Display` print
//! `[redacted]`. Use it for tokens, cookies and Steam Guard codes.

use std::fmt;

/// Serde reads and writes the inner value as is (it is only hidden from
/// `Debug`/`Display`), so tokens can come straight from JSON answers.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Redacted<T>(pub T);

impl<T> Redacted<T> {
    pub fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Command-line arguments with secrets hidden (Epic's one-time
/// `-AUTH_PASSWORD=` code), for printing or logging a launch.
pub fn args_for_log(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|a| match a.split_once('=') {
            Some((k, v)) if !v.is_empty() && k.eq_ignore_ascii_case("-AUTH_PASSWORD") => format!("{k}=[redacted]"),
            _ => a.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::Redacted;

    #[test]
    fn never_prints_the_value() {
        let r = Redacted("refresh-token-123".to_string());
        assert_eq!(format!("{r} {r:?}"), "[redacted] [redacted]");
        assert_eq!(r.expose(), "refresh-token-123");
    }

    #[test]
    fn launch_args_hide_codes() {
        let a = ["-AUTH_LOGIN=unused".to_owned(), "-AUTH_PASSWORD=abc123".to_owned(), "-AUTH_PASSWORD=".to_owned(), "-epicapp=x".to_owned()];
        assert_eq!(super::args_for_log(&a), ["-AUTH_LOGIN=unused", "-AUTH_PASSWORD=[redacted]", "-AUTH_PASSWORD=", "-epicapp=x"]);
    }
}
