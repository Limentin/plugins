//! Lets in only requests with a key that another service knows, and tells the backend whose key it
//! is. What the service said is remembered for a while, by all copies of the plugin together.
//!
//! ```toml
//! [[plugins]]
//! name = "api-key"
//! file = "plugins/api_key.wasm"
//! pools = ["users"]
//! settings = { pool = "users", seconds = 60 }
//! ```

use std::time::Duration;

use limentin_plugin::{Next, Plugin, Reply, Request, Step, call, count, log, read_settings, table};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiKey {
  /// `GET /keys/<key>` there answers with the name of its owner, or with 404.
  pool: String,
  seconds: u32,
}

/// Who a key belongs to. Nobody is an empty name.
fn owner(settings: &ApiKey, key: &str) -> Result<String, String> {
  if let Some(known) = table::get(key) {
    count("remembered", 1);
    return String::from_utf8(known).map_err(|error| error.to_string());
  }
  let answer = call(&settings.pool, "GET", &format!("/keys/{key}"), &[], &[])?;
  let owner = match answer.status {
    200 => String::from_utf8(answer.body).map_err(|error| error.to_string())?,
    404 => String::new(),
    status => return Err(format!("the service answers with status {status}")),
  };
  let owner = owner.trim().to_owned();
  let time = Duration::from_secs(u64::from(settings.seconds));
  table::set(key, &owner, Some(time))?;
  Ok(owner)
}

/// Whether it can be a part of a path as it is.
fn is_key(key: &str) -> bool {
  (1..=100).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

impl Plugin for ApiKey {
  type Visit = ();

  fn start(settings: &str) -> Result<Self, String> {
    read_settings(settings)
  }

  fn steps(&self) -> Vec<Step> {
    vec![Step::Request]
  }

  fn request(&self, (): &mut (), request: &mut Request) -> Next {
    // What a client says about itself never gets through.
    request.remove_header("x-user");
    let key = request.header("x-api-key").filter(|key| is_key(key));
    let owner = key.map_or_else(|| Ok(String::new()), |key| owner(self, &key));
    match owner {
      Ok(owner) if owner.is_empty() => {
        count("refused", 1);
        Next::Answer(Reply::new(401).body("a key, please\n"))
      }
      Ok(owner) => match request.set_header("x-user", owner) {
        Ok(()) => Next::GoOn,
        Err(error) => sorry(&error),
      },
      Err(error) => sorry(&error),
    }
  }
}

fn sorry(error: &str) -> Next {
  log::error(error);
  Next::Answer(Reply::new(503).body("nobody can check the key now\n"))
}

limentin_plugin::plugin!(ApiKey);

#[cfg(test)]
mod tests {
  use super::is_key;

  #[test]
  fn a_key_can_not_lead_to_another_path() {
    assert!(is_key("abc123"));
    for key in ["", "a/b", "a?b", "..", "a b", &"a".repeat(101)] {
      assert!(!is_key(key), "{key:?}");
    }
  }
}
