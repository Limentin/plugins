//! Paths such as `/v1/{name=shops/*}/items/{id}:buy`, as `google.api.http` has them.

use crate::status::decode;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Part {
  Text(String),
  /// `*`
  One,
  /// `**`, which is only at the end.
  Rest,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Variable {
  /// Such as `item.id`.
  field: String,
  /// The parts that it has.
  from: usize,
  to: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Route {
  parts: Vec<Part>,
  variables: Vec<Variable>,
  verb: Option<String>,
}

impl Route {
  /// # Errors
  /// When it isn't such a path.
  pub fn parse(text: &str) -> Result<Self, String> {
    let wrong = || format!("{text:?} is not a path that can be used");
    let mut rest = text.strip_prefix('/').ok_or_else(wrong)?;
    let mut route = Self {
      parts: Vec::new(),
      variables: Vec::new(),
      verb: None,
    };
    // A `:` behind the last `}` and the last `/` begins the verb.
    let after = rest.rfind(['}', '/']).unwrap_or(0);
    if let Some((_, verb)) = rest.get(after..).and_then(|end| end.split_once(':')) {
      route.verb = Some(verb.to_owned());
      let length = rest.len() - verb.len() - 1;
      rest = rest.get(..length).ok_or_else(wrong)?;
    }
    while !rest.is_empty() {
      let after = if let Some(inside) = rest.strip_prefix('{') {
        let (variable, after) = inside.split_once('}').ok_or_else(wrong)?;
        let (field, pattern) = variable.split_once('=').unwrap_or((variable, "*"));
        let from = route.parts.len();
        route.parts.extend(pattern.split('/').map(part));
        route.variables.push(Variable {
          field: field.trim().to_owned(),
          from,
          to: route.parts.len(),
        });
        after
      } else {
        let end = rest.find('/').unwrap_or(rest.len());
        let (text, after) = rest.split_at_checked(end).ok_or_else(wrong)?;
        route.parts.push(part(text));
        after
      };
      rest = match after.strip_prefix('/') {
        Some(rest) => rest,
        None if after.is_empty() => after,
        None => return Err(wrong()),
      };
    }
    let early = route.parts.split_last().map(|(_, early)| early);
    if early.is_some_and(|early| early.contains(&Part::Rest)) {
      return Err(wrong());
    }
    Ok(route)
  }

  /// The fields that the path has, if it fits.
  pub fn find(&self, path: &str) -> Option<Vec<(String, String)>> {
    let path = path.strip_prefix('/')?;
    let path = match &self.verb {
      Some(verb) => path.strip_suffix(verb.as_str())?.strip_suffix(':')?,
      None => path,
    };
    let mut segments: Vec<&str> = path.split('/').collect();
    if self.parts.is_empty() {
      return path.is_empty().then(Vec::new);
    }
    let ends_open = self.parts.last() == Some(&Part::Rest);
    let fits = if ends_open {
      segments.len() + 1 >= self.parts.len()
    } else {
      segments.len() == self.parts.len()
    };
    if !fits {
      return None;
    }
    for (part, segment) in self.parts.iter().zip(&mut segments) {
      match part {
        Part::Text(text) if text != segment => return None,
        Part::One if segment.is_empty() => return None,
        _ => {}
      }
    }
    let last = self.parts.len();
    let fields = self.variables.iter().map(|variable| {
      let to = if ends_open && variable.to == last {
        segments.len()
      } else {
        variable.to
      };
      let value = segments.get(variable.from..to).unwrap_or_default();
      let value: Vec<String> = value.iter().map(|one| decode(one.as_bytes())).collect();
      (variable.field.clone(), value.join("/"))
    });
    Some(fields.collect())
  }
}

fn part(text: &str) -> Part {
  match text {
    "*" => Part::One,
    "**" => Part::Rest,
    text => Part::Text(text.to_owned()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn finds_what_a_path_has() {
    for (route, path, wanted) in [
      ("/v1/items", "/v1/items", Some(vec![])),
      ("/v1/items", "/v1/items/", None),
      ("/v1/{id}", "/v1/a%20b", Some(vec![("id", "a b")])),
      ("/v1/{id}", "/v1/", None),
      ("/v1/{id}:buy", "/v1/7:buy", Some(vec![("id", "7")])),
      ("/v1/{id}:buy", "/v1/7", None),
      (
        "/v1/{name=shops/*}/items/{item.id}",
        "/v1/shops/x/items/3",
        Some(vec![("name", "shops/x"), ("item.id", "3")]),
      ),
      ("/v1/{name=shops/*}", "/v1/other/x", None),
      ("/f/{path=**}", "/f/a/b/c", Some(vec![("path", "a/b/c")])),
      ("/f/{path=**}", "/f", Some(vec![("path", "")])),
      ("/", "/", Some(vec![])),
    ] {
      let found = Route::parse(route).expect(route).find(path);
      let wanted = wanted.map(|fields| {
        let fields = fields.into_iter();
        let fields = fields.map(|(name, value)| (name.to_owned(), value.to_owned()));
        fields.collect::<Vec<_>>()
      });
      assert_eq!(found, wanted, "{route} {path}");
    }
  }

  #[test]
  fn refuses_what_it_can_not_read() {
    for text in ["", "v1", "/{a", "/{a}b", "/**/a"] {
      assert!(Route::parse(text).is_err(), "{text}");
    }
  }
}
