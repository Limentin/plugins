//! Base64 that comes in pieces, and may have more than one end.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;

/// Each piece on its own, so that no message has to wait for the next one.
pub fn encode(bytes: &[u8]) -> Vec<u8> {
  BASE64_STANDARD.encode(bytes).into_bytes()
}

#[derive(Default)]
pub struct Decoder {
  /// Letters that don't make a group of four yet.
  held: Vec<u8>,
}

impl Decoder {
  /// # Errors
  /// When it isn't base64.
  pub fn piece(&mut self, piece: &[u8]) -> Result<Vec<u8>, String> {
    let mut text = std::mem::take(&mut self.held);
    let letters = piece.iter().filter(|byte| !byte.is_ascii_whitespace());
    text.extend(letters);
    self.held = text.split_off(text.len() - text.len() % 4);
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    // A `=` ends one message, and the next one begins in the same text.
    for part in text.chunk_by(|a, b| *a != b'=' || *b == b'=') {
      let decoded = BASE64_STANDARD.decode(part);
      bytes.extend(decoded.map_err(|_| "the body is not base64")?);
    }
    Ok(bytes)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_messages_however_they_are_cut() {
    let text = [encode(b"a"), encode(b"bcd"), encode(b"ef"), encode(b"\0")].concat();
    for size in 1..=text.len() {
      let mut decoder = Decoder::default();
      let mut all = Vec::new();
      for piece in text.chunks(size) {
        all.extend(decoder.piece(piece).expect("base64"));
      }
      assert_eq!(all, b"abcdef\0", "by {size}");
    }
    assert!(Decoder::default().piece(b"a?bc").is_err());
  }
}
