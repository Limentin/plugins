# Plugins: Claude instructions

The Rust kit for plugins of Limentin, and the plugins that come with it. One Rust workspace, built for `wasm32-wasip2`.

## Commands

```bash
cargo test -p replace-text name    # while you work: the narrowest test, on this machine
./build.sh                         # all plugins as WebAssembly
./check.sh                         # once, before you push: CI runs the same
```

`check.sh` needs the engine next to this folder with a release build, and a Python with `grpcio` (`PYTHON=…/venv/bin/python ./check.sh`). `json-to-grpc/test/make.sh` makes `shop.pb` anew.

## Rules

- **The contract belongs to the engine:** `engine/crates/plugin-host/wit/plugin.wit`. `kit/wit/plugin.wit` is a copy, and `check.sh` compares them. Change it there first. Whatever breaks an old plugin needs a new major version.
- The code rules of the engine count here too, with the same lints. Only the kit has `unsafe`, in the code that `wit-bindgen` writes.
- **Decisions apart from the gateway:** what a plugin does with bytes is a plain function or type, tested on this machine with input cut at every place. `test/end_to_end.py` shows that it works in the real gateway.
- **A plugin holds back as little as it can.** Bodies go through in pieces. When one has to be whole, the settings have a limit for it.
- An `Err` of `start` is read by whoever writes the config: say which setting is wrong.
