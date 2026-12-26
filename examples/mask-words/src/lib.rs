//! Writes `*` instead of some words in the text messages of WebSockets.
//!
//! ```toml
//! [[plugins]]
//! name = "mask-words"
//! file = "plugins/mask_words.wasm"
//! settings = { words = ["secret"] }
//! ```

use limentin_plugin::{Change, Plugin, Side, Step, read_settings};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MaskWords {
  words: Vec<String>,
}

fn mask(text: &str, words: &[String]) -> String {
  let mut text = text.to_owned();
  for word in words {
    text = text.replace(word, &"*".repeat(word.chars().count()));
  }
  text
}

impl Plugin for MaskWords {
  type Visit = ();

  fn start(settings: &str) -> Result<Self, String> {
    let settings: Self = read_settings(settings)?;
    if settings.words.iter().any(String::is_empty) {
      return Err("a word can't be empty".to_owned());
    }
    Ok(settings)
  }

  fn steps(&self) -> Vec<Step> {
    vec![Step::TextMessages]
  }

  fn message(&self, (): &mut (), _: Side, _: bool, message: Vec<u8>) -> Change {
    match String::from_utf8(message) {
      Ok(text) => Change::Replace(mask(&text, &self.words).into_bytes()),
      Err(_) => Change::Stop("a text message is not UTF-8".to_owned()),
    }
  }
}

limentin_plugin::plugin!(MaskWords);

#[cfg(test)]
mod tests {
  use super::mask;

  #[test]
  fn each_letter_becomes_a_star() {
    let words = ["secret".to_owned(), "é".to_owned()];
    assert_eq!(mask("a secret, é", &words), "a ******, *");
  }
}
