use aho_corasick::{AhoCorasick, MatchKind};

pub struct Replacer {
  find: AhoCorasick,
  with: Vec<String>,
  longest: usize,
  only_first: bool,
}

/// Of one text.
#[derive(Default)]
pub struct Progress {
  /// The end of the last piece, which could be the start of something to replace.
  held: Vec<u8>,
  is_done: bool,
}

impl Replacer {
  pub fn new(
    pairs: Vec<(String, String)>,
    ignore_case: bool,
    only_first: bool,
  ) -> Result<Self, String> {
    if pairs.is_empty() || pairs.iter().any(|(find, _)| find.is_empty()) {
      return Err("replace needs pairs of find and with, and find can't be empty".to_owned());
    }
    let longest = pairs.iter().map(|(find, _)| find.len()).max();
    let find = AhoCorasick::builder()
      .match_kind(MatchKind::LeftmostFirst)
      .ascii_case_insensitive(ignore_case)
      .build(pairs.iter().map(|(find, _)| find));
    Ok(Self {
      find: find.map_err(|error| error.to_string())?,
      longest: longest.unwrap_or(1),
      with: pairs.into_iter().map(|(_, with)| with).collect(),
      only_first,
    })
  }

  /// What can go on after one more piece.
  pub fn piece(&self, progress: &mut Progress, piece: &[u8]) -> Vec<u8> {
    let mut text = std::mem::take(&mut progress.held);
    text.extend_from_slice(piece);
    // Whatever starts behind this place could go on in the next piece.
    let sure = (text.len() + 1).saturating_sub(self.longest);
    let (new, taken) = self.replace(progress, &text, sure);
    progress.held = text.split_off(taken.min(text.len()));
    new
  }

  pub fn end(&self, progress: &mut Progress) -> Vec<u8> {
    let text = std::mem::take(&mut progress.held);
    self.replace(progress, &text, text.len()).0
  }

  /// The new text for everything that starts before `sure`, and how much of the old text that is.
  fn replace(&self, progress: &mut Progress, text: &[u8], sure: usize) -> (Vec<u8>, usize) {
    let mut new = Vec::with_capacity(text.len());
    let mut from = 0;
    if progress.is_done {
      return (text.to_vec(), text.len());
    }
    for found in self.find.find_iter(text) {
      if found.start() >= sure {
        break;
      }
      new.extend_from_slice(text.get(from..found.start()).unwrap_or_default());
      let with = self.with.get(found.pattern().as_usize());
      new.extend_from_slice(with.map_or(&[], String::as_bytes));
      from = found.end();
      if self.only_first {
        progress.is_done = true;
        new.extend_from_slice(text.get(from..).unwrap_or_default());
        return (new, text.len());
      }
    }
    let to = sure.max(from);
    new.extend_from_slice(text.get(from..to).unwrap_or_default());
    (new, to)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn replacer(pairs: &[(&str, &str)], ignore_case: bool, only_first: bool) -> Replacer {
    let pairs = pairs.iter();
    let pairs = pairs.map(|(find, with)| ((*find).to_owned(), (*with).to_owned()));
    Replacer::new(pairs.collect(), ignore_case, only_first).expect("a replacer")
  }

  fn all(replacer: &Replacer, text: &str, size: usize) -> String {
    let mut progress = Progress::default();
    let mut new = Vec::new();
    for piece in text.as_bytes().chunks(size) {
      new.extend(replacer.piece(&mut progress, piece));
    }
    new.extend(replacer.end(&mut progress));
    String::from_utf8(new).expect("text")
  }

  #[test]
  fn pieces_make_no_difference() {
    let replacer = replacer(
      &[("abcd", "1"), ("ab", "2"), ("é", "e"), ("x", "")],
      false,
      false,
    );
    for (text, wanted) in [
      ("abcd ab abc", "1 2 2c"),
      ("aabcdab", "a12"),
      ("éxéx", "ee"),
      ("", ""),
      ("a", "a"),
      ("nothing here", "nothing here"),
    ] {
      for size in 1..=text.len().max(1) {
        assert_eq!(all(&replacer, text, size), wanted, "{text} by {size}");
      }
    }
  }

  #[test]
  fn can_ignore_the_case_and_stop_after_the_first() {
    for size in 1..5 {
      let any_case = replacer(&[("Ab", "x")], true, false);
      assert_eq!(all(&any_case, "aBabAB", size), "xxx");
      let first = replacer(&[("ab", "x")], false, true);
      assert_eq!(all(&first, "cabab", size), "cxab");
    }
  }

  #[test]
  fn holds_back_no_more_than_it_has_to() {
    let replacer = replacer(&[("abcd", "1")], false, false);
    let mut progress = Progress::default();
    assert_eq!(replacer.piece(&mut progress, b"0123456"), b"0123");
    assert_eq!(replacer.piece(&mut progress, b""), b"");
    assert_eq!(replacer.end(&mut progress), b"456");
  }

  #[test]
  fn refuses_to_look_for_nothing() {
    assert!(Replacer::new(Vec::new(), false, false).is_err());
    assert!(Replacer::new(vec![(String::new(), "a".to_owned())], false, false).is_err());
  }
}
