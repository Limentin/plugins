//! What a plugin for the gateway Limentin is made with.
//!
//! ```ignore
//! use limentin_plugin::{Next, Plugin, Request, Step};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!   type Visit = ();
//!
//!   fn start(_settings: &str) -> Result<Self, String> {
//!     Ok(Self)
//!   }
//!
//!   fn steps(&self) -> Vec<Step> {
//!     vec![Step::Request]
//!   }
//!
//!   fn request(&self, _: &mut (), request: &mut Request) -> Next {
//!     let _ = request.set_header("x-hello", "world");
//!     Next::GoOn
//!   }
//! }
//!
//! limentin_plugin::plugin!(Hello);
//! ```
//!
//! The crate of a plugin has `crate-type = ["cdylib"]` and is built with
//! `cargo build --release --target wasm32-wasip2`.

use std::cell::RefCell;

use serde::de::DeserializeOwned;

/// What `wit-bindgen` made of `wit/plugin.wit`. Only the macro [`plugin!`] needs it.
#[doc(hidden)]
pub mod raw {
  wit_bindgen::generate!({
    path: "wit",
    world: "plugin",
    pub_export_macro: true,
    export_macro_name: "export_plugin",
    default_bindings_module: "limentin_plugin::raw",
  });
}

use raw::limentin::plugin::{gateway, message, types};

/// Names with their values, in their order.
pub type Headers = Vec<(String, Vec<u8>)>;

/// Where a plugin takes part. The gateway doesn't call it for any other step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
  Request,
  RequestBody,
  Answer,
  AnswerBody,
  TextMessages,
  BinaryMessages,
  Bytes,
}

/// What comes after a request or an answer was seen.
#[derive(Debug)]
pub enum Next {
  GoOn,
  /// Goes on without any other step for this plugin, which costs nothing then.
  Leave,
  /// The client gets this instead.
  Answer(Reply),
}

/// A whole answer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reply {
  pub status: u16,
  pub headers: Headers,
  pub body: Vec<u8>,
}

impl Reply {
  #[must_use]
  pub fn new(status: u16) -> Self {
    Self {
      status,
      ..Self::default()
    }
  }

  #[must_use]
  pub fn header(mut self, name: &str, value: impl AsRef<[u8]>) -> Self {
    self
      .headers
      .push((name.to_owned(), value.as_ref().to_vec()));
    self
  }

  #[must_use]
  pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
    self.body = body.into();
    self
  }
}

/// What becomes of a piece of a body, of a message or of some bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
  Keep,
  /// Nothing at all takes a message out.
  Replace(Vec<u8>),
  /// Breaks off, with a reason for the log.
  Stop(String),
}

/// A whole body, or the end of one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Body {
  pub bytes: Vec<u8>,
  /// Headers that come after the body.
  pub trailers: Headers,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
  Client,
  Server,
}

/// One plugin. The gateway starts several copies of it, and each copy takes care of one request, or
/// one TCP connection, at a time.
pub trait Plugin: Sized + 'static {
  /// What it remembers from one step of a request to the next one.
  type Visit: Default + 'static;

  /// Gets the settings of the config as JSON: see [`read_settings`].
  ///
  /// # Errors
  /// Then the gateway doesn't take the config, and says why.
  fn start(settings: &str) -> Result<Self, String>;

  /// The steps that it wants with these settings.
  fn steps(&self) -> Vec<Step>;

  /// Before the backend gets the request.
  fn request(&self, _visit: &mut Self::Visit, _request: &mut Request) -> Next {
    Next::GoOn
  }

  /// Each piece of the body of the request. They can be cut anywhere.
  fn request_piece(&self, _visit: &mut Self::Visit, _piece: Vec<u8>) -> Change {
    Change::Keep
  }

  /// After the last piece. Gets the trailers, and returns what still follows.
  fn request_end(&self, _visit: &mut Self::Visit, trailers: Headers) -> Body {
    Body {
      bytes: Vec::new(),
      trailers,
    }
  }

  /// Before the client gets the answer.
  fn answer(&self, _visit: &mut Self::Visit, _answer: &mut Answer) -> Next {
    Next::GoOn
  }

  fn answer_piece(&self, _visit: &mut Self::Visit, _piece: Vec<u8>) -> Change {
    Change::Keep
  }

  fn answer_end(&self, _visit: &mut Self::Visit, trailers: Headers) -> Body {
    Body {
      bytes: Vec::new(),
      trailers,
    }
  }

  /// A whole message of a WebSocket.
  fn message(&self, _visit: &mut Self::Visit, _by: Side, _text: bool, _message: Vec<u8>) -> Change {
    Change::Keep
  }

  /// Some bytes of a TCP connection. They can be cut anywhere.
  fn bytes(&self, _visit: &mut Self::Visit, _by: Side, _bytes: Vec<u8>) -> Change {
    Change::Keep
  }
}

/// Reads the settings of the config into a type of the plugin.
///
/// # Errors
/// Says what is wrong with them.
pub fn read_settings<T: DeserializeOwned>(settings: &str) -> Result<T, String> {
  serde_json::from_str(settings).map_err(|error| error.to_string())
}

/// What a request and an answer have in common.
macro_rules! head {
  ($name:ident) => {
    impl $name {
      /// `GET` and so on.
      #[must_use]
      pub fn method(&self) -> String {
        message::method()
      }

      /// With the query.
      #[must_use]
      pub fn path(&self) -> String {
        message::path()
      }

      /// The first one with this name, if it is text.
      #[must_use]
      pub fn header(&self, name: &str) -> Option<String> {
        String::from_utf8(message::header(name)?).ok()
      }

      #[must_use]
      pub fn headers(&self) -> Headers {
        message::all_headers()
      }

      /// Instead of all others with this name.
      ///
      /// # Errors
      /// When there can't be such a header, or it isn't for plugins.
      pub fn set_header(&mut self, name: &str, value: impl AsRef<[u8]>) -> Result<(), String> {
        message::set_header(name, value.as_ref())
      }

      /// # Errors
      /// When there can't be such a header, or it isn't for plugins.
      pub fn add_header(&mut self, name: &str, value: impl AsRef<[u8]>) -> Result<(), String> {
        message::add_header(name, value.as_ref())
      }

      pub fn remove_header(&mut self, name: &str) {
        message::remove_header(name);
      }

      /// Waits for the whole body, which still goes on its way unless [`Self::set_body`] changes it.
      ///
      /// # Errors
      /// When it has more than `most` bytes. It goes on as if nobody had asked.
      pub fn read_body(&mut self, most: u32) -> Result<Body, String> {
        let body = message::read_body(most)?;
        Ok(Body {
          bytes: body.bytes,
          trailers: body.trailers,
        })
      }

      pub fn set_body(&mut self, body: Body) {
        message::set_body(&types::Body {
          bytes: body.bytes,
          trailers: body.trailers,
        });
      }
    }
  };
}

/// The request on its way to the backend.
#[non_exhaustive]
pub struct Request {}

/// The answer on its way to the client.
#[non_exhaustive]
pub struct Answer {}

head!(Request);
head!(Answer);

impl Request {
  /// # Errors
  /// When there is no such method.
  pub fn set_method(&mut self, method: &str) -> Result<(), String> {
    message::set_method(method)
  }

  /// With the query.
  ///
  /// # Errors
  /// When it isn't a path.
  pub fn set_path(&mut self, path: &str) -> Result<(), String> {
    message::set_path(path)
  }

  /// Another pool than the one of the route.
  ///
  /// # Errors
  /// When the config doesn't let the plugin use it.
  pub fn choose_pool(&mut self, pool: &str) -> Result<(), String> {
    message::choose_pool(pool)
  }
}

impl Answer {
  #[must_use]
  pub fn status(&self) -> u16 {
    message::status()
  }

  /// # Errors
  /// When it isn't from 200 to 599.
  pub fn set_status(&mut self, status: u16) -> Result<(), String> {
    message::set_status(status)
  }
}

/// Lines in the log of the gateway.
pub mod log {
  use crate::gateway::{Level, log};

  pub fn info(text: &str) {
    log(Level::Info, text);
  }

  pub fn warning(text: &str) {
    log(Level::Warning, text);
  }

  pub fn error(text: &str) {
    log(Level::Error, text);
  }
}

/// Something that the config lets the plugin know, under `facts`.
#[must_use]
pub fn fact(name: &str) -> Option<String> {
  gateway::fact(name)
}

/// A file that the config lets the plugin read, under `files`.
#[must_use]
pub fn file(name: &str) -> Option<Vec<u8>> {
  gateway::file(name)
}

/// Adds to a counter. The metrics show it as `limentin_plugin_count_total`.
pub fn count(name: &str, more: u64) {
  gateway::count(name, more);
}

/// Asks a server of a pool, and waits for the whole answer.
///
/// # Errors
/// When the config doesn't let the plugin use the pool, or nobody answers.
pub fn call(
  pool: &str,
  method: &str,
  path: &str,
  headers: &[(&str, &str)],
  body: &[u8],
) -> Result<Reply, String> {
  let headers = headers.iter();
  let headers = headers.map(|(name, value)| ((*name).to_owned(), value.as_bytes().to_vec()));
  let reply = gateway::call(
    pool,
    &gateway::Outgoing {
      method: method.to_owned(),
      path: path.to_owned(),
      headers: headers.collect(),
      body: body.to_vec(),
    },
  )?;
  Ok(Reply {
    status: reply.status,
    headers: reply.headers,
    body: reply.body,
  })
}

/// One table for each plugin, which all of its copies share. When it is full, old entries go first.
pub mod table {
  use std::time::Duration;

  use crate::raw::limentin::plugin::table;

  fn milliseconds(time: Option<Duration>) -> u32 {
    time.map_or(0, |time| {
      u32::try_from(time.as_millis()).unwrap_or(u32::MAX).max(1)
    })
  }

  #[must_use]
  pub fn get(key: &str) -> Option<Vec<u8>> {
    table::get(key)
  }

  /// `time`: how long the entry lasts.
  ///
  /// # Errors
  /// When the key or the value is too long.
  pub fn set(key: &str, value: impl AsRef<[u8]>, time: Option<Duration>) -> Result<(), String> {
    table::set(key, value.as_ref(), milliseconds(time))
  }

  /// Adds to a number that begins at 0, and returns it. `time` only counts for a new entry.
  ///
  /// # Errors
  /// When the entry is no number, or the key is too long.
  pub fn add(key: &str, more: i64, time: Option<Duration>) -> Result<i64, String> {
    table::add(key, more, milliseconds(time))
  }

  pub fn remove(key: &str) {
    table::remove(key);
  }
}

/// A started plugin and the request that it takes care of.
#[doc(hidden)]
pub struct Holder<P: Plugin>(RefCell<Option<(P, P::Visit)>>);

impl<P: Plugin> Default for Holder<P> {
  fn default() -> Self {
    Self(RefCell::new(None))
  }
}

fn next(next: Next) -> types::Next {
  match next {
    Next::GoOn => types::Next::GoOn,
    Next::Leave => types::Next::Leave,
    Next::Answer(reply) => types::Next::Answer(types::Reply {
      status: reply.status,
      headers: reply.headers,
      body: reply.body,
    }),
  }
}

fn change(change: Change) -> types::Change {
  match change {
    Change::Keep => types::Change::Keep,
    Change::Replace(bytes) => types::Change::Replace(bytes),
    Change::Stop(why) => types::Change::Stop(why),
  }
}

fn body(body: Body) -> types::Body {
  types::Body {
    bytes: body.bytes,
    trailers: body.trailers,
  }
}

fn side(by: types::Side) -> Side {
  match by {
    types::Side::Client => Side::Client,
    types::Side::Server => Side::Server,
  }
}

#[doc(hidden)]
impl<P: Plugin> Holder<P> {
  pub fn start(&self, settings: &str) -> Result<types::Steps, String> {
    let plugin = P::start(settings)?;
    let steps = plugin.steps().into_iter().map(|step| match step {
      Step::Request => types::Steps::REQUEST,
      Step::RequestBody => types::Steps::REQUEST_BODY,
      Step::Answer => types::Steps::ANSWER,
      Step::AnswerBody => types::Steps::ANSWER_BODY,
      Step::TextMessages => types::Steps::TEXT_MESSAGES,
      Step::BinaryMessages => types::Steps::BINARY_MESSAGES,
      Step::Bytes => types::Steps::BYTES,
    });
    let steps = steps.fold(types::Steps::empty(), |all, step| all | step);
    *self.0.borrow_mut() = Some((plugin, P::Visit::default()));
    Ok(steps)
  }

  pub fn begin(&self) {
    if let Some((_, visit)) = &mut *self.0.borrow_mut() {
      *visit = P::Visit::default();
    }
  }

  /// `otherwise` is for a gateway that calls a step before the start, which none does.
  fn with<T>(&self, otherwise: T, run: impl FnOnce(&P, &mut P::Visit) -> T) -> T {
    match &mut *self.0.borrow_mut() {
      Some((plugin, visit)) => run(plugin, visit),
      None => otherwise,
    }
  }

  pub fn request(&self) -> types::Next {
    next(self.with(Next::GoOn, |plugin, visit| {
      plugin.request(visit, &mut Request {})
    }))
  }

  pub fn request_piece(&self, piece: Vec<u8>) -> types::Change {
    change(self.with(Change::Keep, |plugin, visit| {
      plugin.request_piece(visit, piece)
    }))
  }

  pub fn request_end(&self, trailers: Headers) -> types::Body {
    body(self.with(Body::default(), |plugin, visit| {
      plugin.request_end(visit, trailers)
    }))
  }

  pub fn answer(&self) -> types::Next {
    next(self.with(Next::GoOn, |plugin, visit| {
      plugin.answer(visit, &mut Answer {})
    }))
  }

  pub fn answer_piece(&self, piece: Vec<u8>) -> types::Change {
    change(self.with(Change::Keep, |plugin, visit| {
      plugin.answer_piece(visit, piece)
    }))
  }

  pub fn answer_end(&self, trailers: Headers) -> types::Body {
    body(self.with(Body::default(), |plugin, visit| {
      plugin.answer_end(visit, trailers)
    }))
  }

  pub fn message(&self, by: types::Side, is_text: bool, message: Vec<u8>) -> types::Change {
    change(self.with(Change::Keep, |plugin, visit| {
      plugin.message(visit, side(by), is_text, message)
    }))
  }

  pub fn bytes(&self, by: types::Side, bytes: Vec<u8>) -> types::Change {
    change(self.with(Change::Keep, |plugin, visit| {
      plugin.bytes(visit, side(by), bytes)
    }))
  }
}

/// Makes a type with [`Plugin`] the plugin of this crate.
#[macro_export]
macro_rules! plugin {
  ($plugin:ty) => {
    #[expect(unsafe_code, reason = "the gateway finds the plugin by the names of its functions")]
    mod limentin_plugin_export {
      use $crate::raw::limentin::plugin::types::{Body, Change, Headers, Next, Side, Steps};

      thread_local! {
        static HOLDER: $crate::Holder<super::Exported> = $crate::Holder::default();
      }

      struct Export;

      impl $crate::raw::Guest for Export {
        fn start(settings: String) -> Result<Steps, String> {
          HOLDER.with(|holder| holder.start(&settings))
        }

        fn begin() {
          HOLDER.with(|holder| holder.begin());
        }

        fn on_request() -> Next {
          HOLDER.with(|holder| holder.request())
        }

        fn on_request_body(piece: Vec<u8>) -> Change {
          HOLDER.with(|holder| holder.request_piece(piece))
        }

        fn on_request_end(trailers: Headers) -> Body {
          HOLDER.with(|holder| holder.request_end(trailers))
        }

        fn on_answer() -> Next {
          HOLDER.with(|holder| holder.answer())
        }

        fn on_answer_body(piece: Vec<u8>) -> Change {
          HOLDER.with(|holder| holder.answer_piece(piece))
        }

        fn on_answer_end(trailers: Headers) -> Body {
          HOLDER.with(|holder| holder.answer_end(trailers))
        }

        fn on_message(by: Side, is_text: bool, message: Vec<u8>) -> Change {
          HOLDER.with(|holder| holder.message(by, is_text, message))
        }

        fn on_bytes(by: Side, piece: Vec<u8>) -> Change {
          HOLDER.with(|holder| holder.bytes(by, piece))
        }
      }

      $crate::raw::export_plugin!(Export with_types_in $crate::raw);
    }

    use $plugin as Exported;
  };
}
