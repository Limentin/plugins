//! How a call went.

use limentin_plugin::Headers;
use serde_json::json;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
  pub code: u16,
  pub text: String,
}

impl Status {
  pub fn new(code: u16, text: impl Into<String>) -> Self {
    Self {
      code,
      text: text.into(),
    }
  }

  /// `None` if there is none in these headers.
  pub fn read(headers: &Headers) -> Option<Self> {
    let find = |wanted: &str| {
      let mut headers = headers.iter();
      headers
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| value.as_slice())
    };
    let code = std::str::from_utf8(find("grpc-status")?).ok()?;
    Some(Self {
      code: code.trim().parse().unwrap_or(2),
      text: find("grpc-message").map(decode).unwrap_or_default(),
    })
  }

  /// <https://github.com/googleapis/googleapis/blob/master/google/rpc/code.proto>
  pub fn http(&self) -> u16 {
    match self.code {
      0 => 200,
      1 => 499,
      3 | 9 | 11 => 400,
      4 => 504,
      5 => 404,
      6 | 10 => 409,
      7 => 403,
      8 => 429,
      12 => 501,
      14 => 503,
      16 => 401,
      _ => 500,
    }
  }

  pub fn json(&self) -> Vec<u8> {
    let json = json!({ "code": self.code, "message": self.text });
    json.to_string().into_bytes()
  }
}

/// Text in which everything special is written as `%` and two digits.
pub fn decode(text: &[u8]) -> String {
  let mut bytes = Vec::with_capacity(text.len());
  let mut rest = text;
  while let Some((first, after)) = rest.split_first() {
    rest = after;
    let hex = after.first_chunk::<2>().filter(|_| *first == b'%');
    let byte = hex.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
    if let Some(byte) = byte {
      bytes.push(byte);
      rest = after.get(2..).unwrap_or_default();
    } else {
      bytes.push(*first);
    }
  }
  String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_the_status_of_a_call() {
    let headers = vec![
      ("grpc-status".to_owned(), b"5".to_vec()),
      ("grpc-message".to_owned(), b"no caf%C3%A9 100%".to_vec()),
    ];
    let status = Status::read(&headers).expect("a status");
    assert_eq!(status, Status::new(5, "no café 100%"));
    assert_eq!(status.http(), 404);
    assert_eq!(
      status.json(),
      r#"{"code":5,"message":"no café 100%"}"#.as_bytes()
    );
    assert_eq!(Status::read(&Vec::new()), None);
  }
}
