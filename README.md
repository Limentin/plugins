# Limentin plugins

The Rust kit for plugins of the gateway [Limentin](https://github.com/Limentin/engine), and the plugins that come with it. A plugin is a WebAssembly file that runs in a sandbox inside the gateway.

| Folder | Holds | Like |
|---|---|---|
| `kit` | The crate `limentin-plugin`: what a plugin is written with | |
| `replace-text` | Replaces text in answers, piece by piece | `sub_filter` of NGINX |
| `grpc-web` | Lets browsers call gRPC servers | the gRPC-Web filter of Envoy |
| `json-to-grpc` | Lets clients with JSON call gRPC servers, with the paths of `google.api.http` if there are some | the JSON transcoder of Envoy |
| `examples/rewrite` | The smallest one: another path and a header | |
| `examples/api-key` | Asks another service who a key belongs to, and remembers it | `auth_request` |
| `examples/mask-words` | Changes the messages of WebSockets | |

The settings of each are at the top of its `src/lib.rs`.

```bash
./build.sh    # target/wasm32-wasip2/release/*.wasm
./check.sh    # everything that must pass before a push
```

## A plugin of your own

```toml
# Cargo.toml
[package]
name = "hello"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
limentin-plugin = { git = "ssh://git@github.com/Limentin/plugins.git" }
```

```rust
use limentin_plugin::{Next, Plugin, Request, Step};

struct Hello;

impl Plugin for Hello {
  type Visit = ();

  fn start(_settings: &str) -> Result<Self, String> {
    Ok(Self)
  }

  fn steps(&self) -> Vec<Step> {
    vec![Step::Request]
  }

  fn request(&self, _: &mut (), request: &mut Request) -> Next {
    let _ = request.set_header("x-hello", "world");
    Next::GoOn
  }
}

limentin_plugin::plugin!(Hello);
```

`cargo build --release --target wasm32-wasip2` makes the file. In the config of the gateway, a rule says when it runs:

```toml
rules = [{ plugin = "hello" }]

[[plugins]]
name = "hello"
file = "hello.wasm"
```

## Good to know

- **Ask only for the steps you need.** Every piece of a body is copied into the sandbox and out again.
- **`Next::Leave`** when a request turns out to be none of your business: its other steps then cost nothing.
- **Pieces are cut anywhere,** also in the middle of a word or a letter. Tests should cut them at every place, as those of `replace-text` do.
- **`Visit` is for one request.** What the plugin itself holds is the same for all requests of a copy, and there are many copies. What they share goes into `table`.
- **Text can only be replaced in answers that aren't packed.** `replace-text` asks the server for that.

## Licence

[Apache 2.0](LICENSE)
