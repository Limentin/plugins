//! Sends `/old/…` to `/new/…`. `bench/` of the workspace compares it with a rule of the config and
//! with NGINX and Lua, which do the same.

use limentin_plugin::{Next, Plugin, Request, Step};

struct Rewrite;

impl Plugin for Rewrite {
  type Visit = ();

  fn start(_: &str) -> Result<Self, String> {
    Ok(Self)
  }

  fn steps(&self) -> Vec<Step> {
    vec![Step::Request]
  }

  fn request(&self, (): &mut (), request: &mut Request) -> Next {
    if let Some(rest) = request.path().strip_prefix("/old/") {
      let done = request
        .set_path(&format!("/new/{rest}"))
        .and_then(|()| request.set_header("x-rewritten", "yes"));
      if let Err(error) = done {
        limentin_plugin::log::error(&error);
      }
    }
    Next::GoOn
  }
}

limentin_plugin::plugin!(Rewrite);
