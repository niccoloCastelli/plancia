//! Container logs: the last lines of a container and, when following,
//! every line it writes from then on.

use futures::stream::{BoxStream, StreamExt};
use futures::{AsyncBufReadExt, TryStreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, LogParams};

use crate::object::ObjKey;
use crate::session::{ClusterSession, SessionError, classify};

/// Which lines of a container to read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LogOptions {
    /// Keep the stream open and deliver new lines as they are written.
    pub follow: bool,
    /// The container's previous run, when it was restarted: what it wrote
    /// before it died. Never followed.
    pub previous: bool,
    /// How many of the last lines to start with.
    pub tail: i64,
}

impl Default for LogOptions {
    fn default() -> Self {
        Self { follow: true, previous: false, tail: 500 }
    }
}

/// A line of a log: when the container runtime received it, and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// The RFC 3339 timestamp the server put before the line.
    pub time: String,
    pub text: String,
}

impl LogLine {
    /// Split a line as the server sends it with `timestamps=true`:
    /// `2026-12-01T10:00:00.123456789Z the text`.
    pub fn parse(raw: &str) -> Self {
        let raw = raw.trim_end_matches(['\r', '\n']);
        match raw.split_once(' ') {
            Some((time, text)) if time.len() >= 20 && time.as_bytes()[4] == b'-' && time.ends_with('Z') => {
                Self { time: time.to_string(), text: text.to_string() }
            }
            _ => Self { time: String::new(), text: raw.to_string() },
        }
    }

    /// The time of day, to the second: `10:00:00`.
    pub fn clock(&self) -> &str {
        self.time.get(11..19).unwrap_or_default()
    }
}

impl ClusterSession {
    /// The log of one container of a pod, line by line. The stream ends
    /// when the log does (never, while following a running container), and
    /// yields one error if the log cannot be read.
    pub fn logs(
        &self,
        pod: &ObjKey,
        container: &str,
        options: &LogOptions,
    ) -> BoxStream<'static, Result<LogLine, SessionError>> {
        let api: Api<Pod> = match &pod.namespace {
            Some(namespace) => Api::namespaced(self.client.clone(), namespace),
            None => Api::default_namespaced(self.client.clone()),
        };
        let params = LogParams {
            container: Some(container.to_string()),
            follow: options.follow && !options.previous,
            previous: options.previous,
            tail_lines: Some(options.tail),
            timestamps: true,
            ..LogParams::default()
        };
        let (name, server) = (pod.name.clone(), self.server.clone());
        let action = format!("read the log of {container} in {pod}");
        let opened = async move {
            let fail = move |err: kube::Error| classify(err, &server, &action);
            match api.log_stream(&name, &params).await {
                Ok(reader) => {
                    let fail = fail.clone();
                    reader
                        .lines()
                        .map_ok(|line| LogLine::parse(&line))
                        .map_err(move |err| fail(kube::Error::ReadEvents(err)))
                        .boxed()
                }
                Err(err) => futures::stream::once(async move { Err(fail(err)) }).boxed(),
            }
        };
        futures::stream::once(opened).flatten().boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_split_into_its_time_and_text() {
        let line = LogLine::parse("2026-12-01T10:00:00.123456789Z listening on :8080\n");
        assert_eq!((line.clock(), line.text.as_str()), ("10:00:00", "listening on :8080"));
        // Without a timestamp the whole line is text; so is one that only looks like it.
        let plain = LogLine::parse("no time here");
        assert_eq!((plain.time.as_str(), plain.text.as_str(), plain.clock()), ("", "no time here", ""));
        assert_eq!(LogLine::parse("2026-12-01T10:00:00Z").text, "2026-12-01T10:00:00Z");
        assert_eq!(LogLine::parse("2026-12-01T10:00:00Z ").text, "");
    }
}
