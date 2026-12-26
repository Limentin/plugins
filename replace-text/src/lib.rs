//! Replaces text in answers, piece by piece, as `sub_filter` of NGINX does.
//!
//! ```toml
//! [[plugins]]
//! name = "replace-text"
//! file = "plugins/replace_text.wasm"
//!
//! [plugins.settings]
//! replace = [{ find = "http://old.example.com", with = "https://example.com" }]
//! types = ["text/html"]
//! ignore_case = false
//! only_first = false
//! ```

mod replacer;

use limentin_plugin::{Answer, Body, Change, Headers, Next, Plugin, Request, Step, log};
use serde::Deserialize;

use crate::replacer::{Progress, Replacer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
  replace: Vec<Pair>,
  #[serde(default = "html")]
  types: Vec<String>,
  #[serde(default)]
  ignore_case: bool,
  /// Of all of them, only the first place in each answer.
  #[serde(default)]
  only_first: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
  find: String,
  with: String,
}

fn html() -> Vec<String> {
  vec!["text/html".to_owned()]
}

struct ReplaceText {
  replacer: Replacer,
  types: Vec<String>,
}

/// Whether `text/html; charset=utf-8` is one of the types.
fn is_one_of(kind: &str, types: &[String]) -> bool {
  let kind = kind.split(';').next().unwrap_or_default().trim();
  types.iter().any(|one| one.eq_ignore_ascii_case(kind))
}

impl Plugin for ReplaceText {
  type Visit = Progress;

  fn start(settings: &str) -> Result<Self, String> {
    let settings: Settings = limentin_plugin::read_settings(settings)?;
    let pairs = settings.replace.into_iter();
    let pairs = pairs.map(|pair| (pair.find, pair.with)).collect();
    Ok(Self {
      replacer: Replacer::new(pairs, settings.ignore_case, settings.only_first)?,
      types: settings.types,
    })
  }

  fn steps(&self) -> Vec<Step> {
    vec![Step::Request, Step::Answer, Step::AnswerBody]
  }

  fn request(&self, _: &mut Progress, request: &mut Request) -> Next {
    // The text has to come unpacked and in one piece. The gateway packs it for the client.
    request.remove_header("accept-encoding");
    request.remove_header("range");
    Next::GoOn
  }

  fn answer(&self, _: &mut Progress, answer: &mut Answer) -> Next {
    let kind = answer.header("content-type").unwrap_or_default();
    if !is_one_of(&kind, &self.types) {
      return Next::Leave;
    }
    if let Some(coding) = answer.header("content-encoding") {
      log::warning(&format!(
        "an answer stays as it is, because it is packed ({coding})"
      ));
      return Next::Leave;
    }
    // They were about another text.
    for name in [
      "last-modified",
      "etag",
      "accept-ranges",
      "content-md5",
      "digest",
    ] {
      answer.remove_header(name);
    }
    Next::GoOn
  }

  fn answer_piece(&self, progress: &mut Progress, piece: Vec<u8>) -> Change {
    Change::Replace(self.replacer.piece(progress, &piece))
  }

  fn answer_end(&self, progress: &mut Progress, trailers: Headers) -> Body {
    Body {
      bytes: self.replacer.end(progress),
      trailers,
    }
  }
}

limentin_plugin::plugin!(ReplaceText);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn knows_types_with_more_behind_them() {
    let types = html();
    assert!(is_one_of("Text/HTML; charset=utf-8", &types));
    assert!(!is_one_of("text/htmlx", &types));
    assert!(!is_one_of("", &types));
  }
}
