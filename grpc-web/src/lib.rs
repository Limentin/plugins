//! Lets browsers speak to gRPC servers: turns gRPC-Web, which a page can send, into gRPC, and the
//! answers back. <https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-WEB.md>
//!
//! ```toml
//! [[plugins]]
//! name = "grpc-web"
//! file = "plugins/grpc_web.wasm"
//! settings = { origins = ["https://shop.example.com"] }
//! ```

mod base;

use limentin_plugin::{
  Answer, Body, Change, Headers, Next, Plugin, Reply, Request, Step, log, read_settings,
};
use serde::Deserialize;

use crate::base::Decoder;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrpcWeb {
  /// Pages of other sites that may call. `*` is everybody. Pages of the same site always may.
  #[serde(default)]
  origins: Vec<String>,
}

#[derive(Default)]
struct Visit {
  /// Whether the client can only read text.
  is_text: bool,
  /// `+proto` or something like it.
  format: String,
  origin: Option<String>,
  request: Decoder,
}

const KIND: &str = "application/grpc";

/// Whether this is gRPC-Web, whether it is text, and what follows, such as `+proto`.
fn read_kind(kind: &str) -> Option<(bool, &str)> {
  let rest = kind.trim().strip_prefix("application/grpc-web")?;
  let (is_text, rest) = match rest.strip_prefix("-text") {
    Some(rest) => (true, rest),
    None => (false, rest),
  };
  let format = rest.split(';').next().unwrap_or_default().trim();
  (format.is_empty() || format.starts_with('+')).then_some((is_text, format))
}

/// The last message of an answer: the trailers, as a page can read them.
fn last_message(trailers: &Headers) -> Vec<u8> {
  let mut text = Vec::new();
  for (name, value) in trailers {
    text.extend_from_slice(name.to_ascii_lowercase().as_bytes());
    text.extend_from_slice(b": ");
    text.extend_from_slice(value);
    text.extend_from_slice(b"\r\n");
  }
  // Nobody sends trailers of 4 GB.
  let length = u32::try_from(text.len()).unwrap_or(u32::MAX);
  let mut message = vec![0x80];
  message.extend_from_slice(&length.to_be_bytes());
  message.append(&mut text);
  message
}

impl GrpcWeb {
  fn allows(&self, origin: &str) -> bool {
    self.origins.iter().any(|one| one == "*" || one == origin)
  }

  fn change(request: &mut Request, visit: &Visit) -> Result<(), String> {
    request.set_header("content-type", format!("{KIND}{}", visit.format))?;
    // Every gRPC client says it, and some servers insist.
    request.set_header("te", "trailers")?;
    request.remove_header("x-grpc-web");
    request.remove_header("accept");
    request.remove_header("accept-encoding");
    Ok(())
  }

  fn change_answer(answer: &mut Answer, visit: &Visit) -> Result<(), String> {
    if let Some(origin) = &visit.origin {
      answer.set_header("access-control-allow-origin", origin)?;
      answer.set_header(
        "access-control-expose-headers",
        "grpc-status,grpc-message,grpc-status-details-bin",
      )?;
      answer.add_header("vary", "origin")?;
    }
    let is_grpc = answer
      .header("content-type")
      .is_some_and(|kind| kind.starts_with(KIND));
    if !is_grpc {
      return Ok(());
    }
    let text = if visit.is_text { "-text" } else { "" };
    let kind = format!("{KIND}-web{text}{}", visit.format);
    answer.set_header("content-type", kind)
  }
}

/// The answer to a browser that asks whether its page may call.
fn permission(origin: &str, request: &Request) -> Reply {
  let headers = request.header("access-control-request-headers");
  let headers = headers.unwrap_or_else(|| "content-type,x-grpc-web,x-user-agent".to_owned());
  Reply::new(204)
    .header("access-control-allow-origin", origin)
    .header("access-control-allow-methods", "POST")
    .header("access-control-allow-headers", headers)
    .header("access-control-max-age", "7200")
    .header("vary", "origin")
}

impl Plugin for GrpcWeb {
  type Visit = Visit;

  fn start(settings: &str) -> Result<Self, String> {
    read_settings(settings)
  }

  fn steps(&self) -> Vec<Step> {
    vec![
      Step::Request,
      Step::RequestBody,
      Step::Answer,
      Step::AnswerBody,
    ]
  }

  fn request(&self, visit: &mut Visit, request: &mut Request) -> Next {
    let origin = request.header("origin");
    let origin = origin.filter(|origin| self.allows(origin));
    if request.method() == "OPTIONS" {
      let asks = request.header("access-control-request-method").is_some();
      return match origin.filter(|_| asks) {
        Some(origin) => Next::Answer(permission(&origin, request)),
        None => Next::Leave,
      };
    }
    let kind = request.header("content-type").unwrap_or_default();
    let Some((is_text, format)) = read_kind(&kind) else {
      return Next::Leave;
    };
    visit.is_text = is_text;
    format.clone_into(&mut visit.format);
    visit.origin = origin;
    if let Err(error) = Self::change(request, visit) {
      log::error(&error);
    }
    Next::GoOn
  }

  fn request_piece(&self, visit: &mut Visit, piece: Vec<u8>) -> Change {
    if !visit.is_text {
      return Change::Keep;
    }
    match visit.request.piece(&piece) {
      Ok(bytes) => Change::Replace(bytes),
      Err(error) => Change::Stop(error),
    }
  }

  fn answer(&self, visit: &mut Visit, answer: &mut Answer) -> Next {
    if let Err(error) = Self::change_answer(answer, visit) {
      log::error(&error);
    }
    // Without a message, the status is among the headers, where a page finds it too.
    let is_over = answer.header("grpc-status").is_some();
    let kind = answer.header("content-type").unwrap_or_default();
    if is_over || !kind.starts_with(KIND) {
      return Next::Leave;
    }
    Next::GoOn
  }

  fn answer_piece(&self, visit: &mut Visit, piece: Vec<u8>) -> Change {
    if visit.is_text {
      Change::Replace(base::encode(&piece))
    } else {
      Change::Keep
    }
  }

  fn answer_end(&self, visit: &mut Visit, trailers: Headers) -> Body {
    let message = last_message(&trailers);
    Body {
      bytes: if visit.is_text {
        base::encode(&message)
      } else {
        message
      },
      trailers: Vec::new(),
    }
  }
}

limentin_plugin::plugin!(GrpcWeb);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn knows_its_types() {
    for (kind, wanted) in [
      ("application/grpc-web", Some((false, ""))),
      ("application/grpc-web+proto", Some((false, "+proto"))),
      ("application/grpc-web-text; a=b", Some((true, ""))),
      ("application/grpc-web-text+proto", Some((true, "+proto"))),
      ("application/grpc", None),
      ("application/grpc-website", None),
      ("", None),
    ] {
      assert_eq!(read_kind(kind), wanted, "{kind}");
    }
  }

  #[test]
  fn trailers_become_a_message() {
    let trailers = vec![("Grpc-Status".to_owned(), b"0".to_vec())];
    let mut wanted = vec![0x80, 0, 0, 0, 16];
    wanted.extend_from_slice(b"grpc-status: 0\r\n");
    assert_eq!(last_message(&trailers), wanted);
    assert_eq!(last_message(&Vec::new()), [0x80, 0, 0, 0, 0]);
  }
}
