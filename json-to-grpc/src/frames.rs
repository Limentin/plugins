//! Messages of gRPC, each with its length in front.

/// More is no message, but a mistake or an attack.
const LONGEST: usize = 16 * 1024 * 1024;

pub fn write(message: &[u8]) -> Vec<u8> {
  let length = u32::try_from(message.len()).unwrap_or(u32::MAX);
  let mut frame = vec![0];
  frame.extend_from_slice(&length.to_be_bytes());
  frame.extend_from_slice(message);
  frame
}

#[derive(Default)]
pub struct Frames {
  /// The start of a message that isn't whole yet.
  held: Vec<u8>,
}

impl Frames {
  /// The messages that are whole after one more piece.
  ///
  /// # Errors
  /// When one is packed, which nobody asked for, or too long.
  pub fn piece(&mut self, piece: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    self.held.extend_from_slice(piece);
    let mut messages = Vec::new();
    let mut rest = self.held.as_slice();
    while let Some((head, after)) = rest.split_first_chunk::<5>() {
      let [packed, length @ ..] = *head;
      let length = usize::try_from(u32::from_be_bytes(length)).unwrap_or(usize::MAX);
      if packed != 0 {
        return Err("a message is packed, which nobody asked for".to_owned());
      }
      if length > LONGEST {
        return Err("a message is too long".to_owned());
      }
      let Some((message, after)) = after.split_at_checked(length) else {
        break;
      };
      messages.push(message.to_vec());
      rest = after;
    }
    self.held = rest.to_vec();
    Ok(messages)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn finds_messages_however_they_are_cut() {
    let all = [write(b"one"), write(b""), write(b"three")].concat();
    for size in 1..=all.len() {
      let mut frames = Frames::default();
      let mut messages = Vec::new();
      for piece in all.chunks(size) {
        messages.extend(frames.piece(piece).expect("messages"));
      }
      assert_eq!(messages, [&b"one"[..], b"", b"three"], "by {size}");
    }
  }

  #[test]
  fn refuses_packed_and_long_ones() {
    assert!(Frames::default().piece(&[1, 0, 0, 0, 0]).is_err());
    assert!(Frames::default().piece(&[0, 255, 0, 0, 0]).is_err());
  }
}
