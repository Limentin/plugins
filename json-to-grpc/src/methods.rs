//! What the servers offer, and JSON for their messages.

use std::collections::HashMap;

use prost::Message;
use prost_reflect::{
  DescriptorPool, DynamicMessage, FieldDescriptor, Kind, MessageDescriptor, MethodDescriptor, Value,
};
use serde_json::{Map, Value as Json};

use crate::route::Route;
use crate::status::{Status, decode};

pub struct Methods {
  /// By their path in gRPC.
  by_path: HashMap<String, Method>,
  bound: Vec<Binding>,
}

#[derive(Clone)]
pub struct Method(MethodDescriptor);

/// One way to call a method.
struct Binding {
  http: String,
  route: Route,
  /// The field that the body is, `*` for all others, or nothing.
  body: String,
  method: Method,
}

/// A request that somebody wants to make.
pub struct Call {
  pub method: Method,
  body: String,
  fields: Vec<(String, String)>,
}

fn wrong(text: impl Into<String>) -> Status {
  Status::new(3, text)
}

impl Methods {
  /// Reads what `protoc --descriptor_set_out` wrote.
  ///
  /// # Errors
  /// When it is something else, or a path in it can't be used.
  pub fn read(file: &[u8]) -> Result<Self, String> {
    let pool = DescriptorPool::decode(file).map_err(|error| error.to_string())?;
    let http = pool.get_extension_by_name("google.api.http");
    let mut all = Self {
      by_path: HashMap::new(),
      bound: Vec::new(),
    };
    for method in pool.services().flat_map(|service| {
      let methods: Vec<_> = service.methods().collect();
      methods
    }) {
      let options = method.options();
      let method = Method(method);
      if let Some(http) = &http
        && options.has_extension(http)
        && let Value::Message(rule) = &*options.get_extension(http)
      {
        all.bind(&method, rule)?;
      }
      all.by_path.insert(method.path(), method);
    }
    if all.by_path.is_empty() {
      return Err("the descriptors have no service".to_owned());
    }
    Ok(all)
  }

  fn bind(&mut self, method: &Method, rule: &DynamicMessage) -> Result<(), String> {
    let text = |message: &DynamicMessage, name: &str| {
      let value = message.get_field_by_name(name);
      value.and_then(|value| value.as_str().map(str::to_owned))
    };
    let body = text(rule, "body").unwrap_or_default();
    let mut ways: Vec<(String, String)> = Vec::new();
    for http in ["get", "put", "post", "delete", "patch"] {
      let path = text(rule, http).filter(|path| !path.is_empty());
      ways.extend(path.map(|path| (http.to_uppercase(), path)));
    }
    if let Some(custom) = rule.get_field_by_name("custom")
      && let Value::Message(custom) = &*custom
    {
      let way = text(custom, "kind").zip(text(custom, "path"));
      ways.extend(way.filter(|(kind, _)| !kind.is_empty()));
    }
    for (http, path) in ways {
      self.bound.push(Binding {
        http,
        route: Route::parse(&path)?,
        body: body.clone(),
        method: method.clone(),
      });
    }
    if let Some(more) = rule.get_field_by_name("additional_bindings")
      && let Value::List(more) = &*more
    {
      for rule in more {
        if let Value::Message(rule) = rule {
          self.bind(method, rule)?;
        }
      }
    }
    Ok(())
  }

  pub fn find(&self, http: &str, path: &str) -> Option<Call> {
    let mut bound = self.bound.iter().filter(|one| one.http == http);
    let found = bound.find_map(|one| Some((one, one.route.find(path)?)));
    if let Some((binding, fields)) = found {
      return Some(Call {
        method: binding.method.clone(),
        body: binding.body.clone(),
        fields,
      });
    }
    let method = self.by_path.get(path).filter(|_| http == "POST")?;
    Some(Call {
      method: method.clone(),
      body: "*".to_owned(),
      fields: Vec::new(),
    })
  }
}

impl Method {
  pub fn path(&self) -> String {
    let service = self.0.parent_service().full_name();
    format!("/{service}/{}", self.0.name())
  }

  pub fn takes_a_stream(&self) -> bool {
    self.0.is_client_streaming()
  }

  pub fn gives_a_stream(&self) -> bool {
    self.0.is_server_streaming()
  }

  /// An answer of the server as JSON.
  pub fn json(&self, message: &[u8]) -> Result<Vec<u8>, Status> {
    let message = DynamicMessage::decode(self.0.output(), message);
    let message = message.map_err(|error| Status::new(13, error.to_string()))?;
    serde_json::to_vec(&message).map_err(|error| Status::new(13, error.to_string()))
  }
}

impl Call {
  /// The message for the server.
  pub fn message(&self, query: &str, body: &[u8]) -> Result<Vec<u8>, Status> {
    let input = self.method.0.input();
    let is_empty = body.iter().all(u8::is_ascii_whitespace);
    let read =
      || serde_json::from_slice::<Json>(body).map_err(|error| wrong(format!("the body: {error}")));
    let mut all = match self.body.as_str() {
      "" => Map::new(),
      _ if is_empty => Map::new(),
      "*" => match read()? {
        Json::Object(all) => all,
        _ => return Err(wrong("the body has to be a JSON object")),
      },
      field => Map::from_iter([(field.to_owned(), read()?)]),
    };
    // With `*`, everything is in the body already.
    if self.body != "*" {
      put_query(&mut all, &input, query)?;
    }
    for (name, value) in &self.fields {
      put(&mut all, &input, name, value.clone())?;
    }
    let message = DynamicMessage::deserialize(input, Json::Object(all));
    let message = message.map_err(|error| wrong(error.to_string()))?;
    Ok(message.encode_to_vec())
  }
}

/// Of a name such as `item.id`. No message is that deep, and each one is a call inside a call.
const MOST_STEPS: usize = 32;

/// Sets the fields that a query names.
fn put_query(
  all: &mut Map<String, Json>,
  message: &MessageDescriptor,
  query: &str,
) -> Result<(), Status> {
  for pair in query.split('&').filter(|pair| !pair.is_empty()) {
    let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
    let text = |text: &str| decode(text.replace('+', " ").as_bytes());
    let name = text(name);
    if name.split('.').count() > MOST_STEPS {
      return Err(wrong("a name in the query has too many parts"));
    }
    put(all, message, &name, text(value))?;
  }
  Ok(())
}

/// Sets a field such as `item.id` to a value that came as text.
fn put(
  all: &mut Map<String, Json>,
  message: &MessageDescriptor,
  path: &str,
  value: String,
) -> Result<(), Status> {
  let unknown = || wrong(format!("there is no field {path}"));
  let (first, rest) = match path.split_once('.') {
    Some((first, rest)) => (first, Some(rest)),
    None => (path, None),
  };
  let field = message
    .get_field_by_name(first)
    .or_else(|| message.get_field_by_json_name(first))
    .ok_or_else(unknown)?;
  // Both names are allowed, but only one of them at a time.
  let name = if all.contains_key(field.json_name()) {
    field.json_name().to_owned()
  } else {
    field.name().to_owned()
  };
  let Some(rest) = rest else {
    let value = json_of(&field, value);
    if field.is_list() {
      let list = all.entry(name).or_insert_with(|| Json::Array(Vec::new()));
      if let Json::Array(list) = list {
        list.push(value);
      }
    } else {
      all.insert(name, value);
    }
    return Ok(());
  };
  let Kind::Message(inner) = field.kind() else {
    return Err(unknown());
  };
  match all.entry(name).or_insert_with(|| Json::Object(Map::new())) {
    Json::Object(all) => put(all, &inner, rest, value),
    _ => Err(unknown()),
  }
}

/// JSON has numbers as text too, but not `true`.
fn json_of(field: &FieldDescriptor, value: String) -> Json {
  match (field.kind(), value.as_str()) {
    (Kind::Bool, "true") => Json::Bool(true),
    (Kind::Bool, "false") => Json::Bool(false),
    (Kind::Enum(_), number) if number.parse::<i32>().is_ok() => {
      number.parse::<i32>().map_or(Json::Null, Json::from)
    }
    _ => Json::String(value),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// `test/shop.proto`, made by `test/make.sh`.
  const SHOP: &[u8] = include_bytes!("../test/shop.pb");

  fn methods() -> Methods {
    Methods::read(SHOP).expect("a shop")
  }

  /// What the server would get, as JSON.
  fn sent(http: &str, path: &str, body: &str) -> Result<(String, String), Status> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let call = methods().find(http, path).expect("a method");
    let bytes = call.message(query, body.as_bytes())?;
    let message = DynamicMessage::decode(call.method.0.input(), bytes.as_slice());
    let json = serde_json::to_string(&message.expect("a message")).expect("JSON");
    Ok((call.method.path(), json))
  }

  #[test]
  fn makes_messages_of_paths_queries_and_bodies() {
    for (http, path, body, method, wanted) in [
      (
        "GET",
        "/v1/items/a%2Fb?tags=x&tags=y&limit=5&deep.on=true",
        "",
        "Get",
        r#"{"id":"a/b","limit":"5","tags":["x","y"],"deep":{"on":true}}"#,
      ),
      (
        "PUT",
        "/v1/items/7",
        r#"{"name":"tea","price":2.5}"#,
        "Put",
        r#"{"id":"7","item":{"name":"tea","price":2.5}}"#,
      ),
      (
        "POST",
        "/v1/items/7:buy",
        r#"{"count":2}"#,
        "Buy",
        r#"{"id":"7","count":2}"#,
      ),
      (
        "POST",
        "/shop.v1.Shop/Get",
        r#"{"id":"1"}"#,
        "Get",
        r#"{"id":"1"}"#,
      ),
      ("POST", "/shop.v1.Shop/Get", "", "Get", "{}"),
    ] {
      let got = sent(http, path, body).expect(path);
      assert_eq!(got.0, format!("/shop.v1.Shop/{method}"));
      assert_eq!(got.1, wanted, "{path}");
    }
  }

  #[test]
  fn says_what_is_wrong_with_a_request() {
    for (http, path, body) in [
      ("GET", "/v1/items/1?other=2", ""),
      ("GET", "/v1/items/1?limit=many", ""),
      ("GET", "/v1/items/1?id.x=1", ""),
      ("PUT", "/v1/items/1", "{"),
      ("POST", "/shop.v1.Shop/Get", "[]"),
      ("POST", "/shop.v1.Shop/Get", r#"{"other":1}"#),
    ] {
      let status = sent(http, path, body).expect_err(path);
      assert_eq!(status.code, 3, "{path}");
    }
  }

  #[test]
  fn a_name_in_a_query_has_an_end() {
    // A message that can hold another one of its kind, as filters and trees do.
    use prost_reflect::prost_types::field_descriptor_proto::{Label, Type};
    use prost_reflect::prost_types::{
      DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet,
    };
    let field = |name: &str, number, kind: Type, of: Option<&str>| FieldDescriptorProto {
      name: Some(name.to_owned()),
      number: Some(number),
      label: Some(Label::Optional.into()),
      r#type: Some(kind.into()),
      type_name: of.map(str::to_owned),
      ..Default::default()
    };
    let tree = DescriptorProto {
      name: Some("Tree".to_owned()),
      field: vec![
        field("in", 1, Type::Message, Some(".Tree")),
        field("id", 2, Type::String, None),
      ],
      ..Default::default()
    };
    let file = FileDescriptorProto {
      name: Some("tree.proto".to_owned()),
      syntax: Some("proto3".to_owned()),
      message_type: vec![tree],
      ..Default::default()
    };
    let pool = DescriptorPool::from_file_descriptor_set(FileDescriptorSet { file: vec![file] });
    let tree = pool
      .expect("a file")
      .get_message_by_name("Tree")
      .expect("a tree");
    let put_deep = |steps: usize| {
      let name = format!("{}id", "in.".repeat(steps - 1));
      put_query(&mut Map::new(), &tree, &format!("{name}=1"))
    };
    put_deep(MOST_STEPS).expect("deep enough for everybody");
    assert_eq!(put_deep(MOST_STEPS + 1).expect_err("too deep").code, 3);
    assert_eq!(put_deep(100_000).expect_err("too deep").code, 3);
  }

  #[test]
  fn leaves_other_requests_alone() {
    let methods = methods();
    assert!(methods.find("GET", "/shop.v1.Shop/Get").is_none());
    assert!(methods.find("GET", "/v2/items/1").is_none());
    assert!(methods.find("DELETE", "/v1/items/1").is_none());
    assert!(Methods::read(b"nonsense").is_err());
  }
}
