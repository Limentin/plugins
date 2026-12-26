//! Lets clients that speak JSON call gRPC servers. A call is `POST /shop.v1.Items/Get`, or whatever
//! `google.api.http` says in the `.proto` files.
//!
//! ```toml
//! [[plugins]]
//! name = "json-to-grpc"
//! file = "plugins/json_to_grpc.wasm"
//! # protoc --include_imports --descriptor_set_out=shop.pb shop.proto
//! files = { descriptors = "shop.pb" }
//! settings = { largest_body = 1048576 }
//! ```

mod frames;
mod methods;
mod route;
mod status;

use limentin_plugin::{
  Answer, Body, Change, Headers, Next, Plugin, Reply, Request, Step, read_settings,
};
use serde::Deserialize;

use crate::frames::Frames;
use crate::methods::{Method, Methods};
use crate::status::Status;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
  /// In bytes, for a request and for an answer that isn't a stream.
  #[serde(default = "megabyte")]
  largest_body: u32,
}

fn megabyte() -> u32 {
  1024 * 1024
}

struct JsonToGrpc {
  methods: Methods,
  largest_body: u32,
}

#[derive(Default)]
struct Visit {
  method: Option<Method>,
  /// Of an answer that is a stream.
  frames: Frames,
}

fn refuse(status: &Status) -> Next {
  Next::Answer(
    Reply::new(status.http())
      .header("content-type", "application/json")
      .body(status.json()),
  )
}

impl JsonToGrpc {
  fn change(&self, visit: &mut Visit, request: &mut Request) -> Result<bool, Status> {
    let path = request.path();
    let (path, query) = path.split_once('?').unwrap_or((&path, ""));
    let Some(call) = self.methods.find(&request.method(), path) else {
      return Ok(false);
    };
    if call.method.takes_a_stream() {
      let text = "a method that takes a stream can't be called with JSON";
      return Err(Status::new(12, text));
    }
    let body = request.read_body(self.largest_body);
    let body = body.map_err(|error| Status::new(3, error))?;
    let message = call.message(query, &body.bytes)?;
    let broken = |error: String| Status::new(13, error);
    request.set_method("POST").map_err(broken)?;
    request.set_path(&call.method.path()).map_err(broken)?;
    request
      .set_header("content-type", "application/grpc+proto")
      .map_err(broken)?;
    request.set_header("te", "trailers").map_err(broken)?;
    for name in ["accept", "accept-encoding"] {
      request.remove_header(name);
    }
    request.set_body(Body {
      bytes: frames::write(&message),
      trailers: Vec::new(),
    });
    visit.method = Some(call.method);
    Ok(true)
  }

  /// The whole answer of a method that gives one message.
  fn whole(&self, method: &Method, answer: &mut Answer) -> Result<Vec<u8>, Status> {
    let body = answer.read_body(self.largest_body);
    let body = body.map_err(|error| Status::new(13, error))?;
    let status = Status::read(&body.trailers).or_else(|| Status::read(&answer.headers()));
    let status = status.ok_or_else(|| {
      let text = format!("the server answers with status {}", answer.status());
      Status::new(14, text)
    })?;
    if status.code != 0 {
      return Err(status);
    }
    let messages = Frames::default().piece(&body.bytes);
    let messages = messages.map_err(|error| Status::new(13, error))?;
    match messages.as_slice() {
      [message] => method.json(message),
      _ => Err(Status::new(13, "the server gave no message, or several")),
    }
  }

  fn lines(visit: &mut Visit, piece: &[u8]) -> Result<Vec<u8>, String> {
    let method = visit.method.as_ref().ok_or("there is no method")?;
    let mut lines = Vec::new();
    for message in visit.frames.piece(piece)? {
      lines.extend(method.json(&message).map_err(|status| status.text)?);
      lines.push(b'\n');
    }
    Ok(lines)
  }
}

impl Plugin for JsonToGrpc {
  type Visit = Visit;

  fn start(settings: &str) -> Result<Self, String> {
    let settings: Settings = read_settings(settings)?;
    let file = limentin_plugin::file("descriptors");
    let file = file.ok_or("it needs files = { descriptors = \"...\" }")?;
    Ok(Self {
      methods: Methods::read(&file)?,
      largest_body: settings.largest_body,
    })
  }

  fn steps(&self) -> Vec<Step> {
    vec![Step::Request, Step::Answer, Step::AnswerBody]
  }

  fn request(&self, visit: &mut Visit, request: &mut Request) -> Next {
    let kind = request.header("content-type").unwrap_or_default();
    // Those who speak gRPC already need nobody.
    if kind.starts_with("application/grpc") {
      return Next::Leave;
    }
    match self.change(visit, request) {
      Ok(true) => Next::GoOn,
      Ok(false) => Next::Leave,
      Err(status) => refuse(&status),
    }
  }

  fn answer(&self, visit: &mut Visit, answer: &mut Answer) -> Next {
    let Some(method) = &visit.method else {
      return Next::Leave;
    };
    let kind = answer.header("content-type").unwrap_or_default();
    if method.gives_a_stream() && kind.starts_with("application/grpc") {
      if let Some(status) = Status::read(&answer.headers()).filter(|status| status.code != 0) {
        return refuse(&status);
      }
      return match answer.set_header("content-type", "application/x-ndjson") {
        Ok(()) => Next::GoOn,
        Err(error) => refuse(&Status::new(13, error)),
      };
    }
    match self.whole(method, answer) {
      Ok(json) => Next::Answer(
        Reply::new(200)
          .header("content-type", "application/json")
          .body(json),
      ),
      Err(status) => refuse(&status),
    }
  }

  fn answer_piece(&self, visit: &mut Visit, piece: Vec<u8>) -> Change {
    match Self::lines(visit, &piece) {
      Ok(lines) => Change::Replace(lines),
      Err(error) => Change::Stop(error),
    }
  }

  fn answer_end(&self, _: &mut Visit, trailers: Headers) -> Body {
    // The status went out long ago, so an error is the last line.
    let status = Status::read(&trailers);
    let status = status.unwrap_or_else(|| Status::new(14, "the server broke off"));
    let bytes = if status.code == 0 {
      Vec::new()
    } else {
      let json = String::from_utf8_lossy(&status.json()).into_owned();
      format!("{{\"error\":{json}}}\n").into_bytes()
    };
    Body {
      bytes,
      trailers: Vec::new(),
    }
  }
}

limentin_plugin::plugin!(JsonToGrpc);
