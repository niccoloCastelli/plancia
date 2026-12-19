# Plancia

A lightweight, fast-loading native Kubernetes desktop UI, inspired by
OpenLens. One native binary built with Rust, [kube](https://kube.rs) and
[iced](https://iced.rs); no Electron, no webview.

*Plancia* is Italian for a ship's bridge, and for a dashboard. Kubernetes is
Greek for helmsman, so this is where the helmsman steers from.

The full specification and roadmap are in [docs/spec.md](docs/spec.md).

## Status

Milestone **M0, Foundation**, is done: the app opens, lists the contexts of
your kubeconfig, connects to the one you choose and shows its Kubernetes
version and namespaces. Several clusters can be open at once, each in its own
tab. The other sidebar sections are placeholders that name the milestone
that brings them. Plancia does not change anything in a cluster yet: M0 only
reads the server version and the namespace list.

## Build and run

You need Rust 1.95 or newer (stable). On Linux, iced uses Vulkan (or OpenGL)
and Wayland or X11 at run time; the packages CI installs on Ubuntu are listed
in `.github/workflows/ci.yml`.

```bash
cargo run --release
```

```bash
cargo run --release -- --context my-context
```

Kubeconfig files come from `KUBECONFIG` (several files separated by `:`) or
`~/.kube/config`. They are merged the way `kubectl` does it: the first file to
define a context wins. Exec plugins and OIDC logins are honoured.

### Without a window

`--check` lists the contexts, connects to one (the current context unless
`--context` names another), prints the server version and the namespaces, and
exits. It only reads.

```bash
cargo run --release -- --check
```

```bash
cargo run --release -- --check --list
```

## Workspace

| Crate | Depends on | Holds |
|---|---|---|
| `plancia-core` | kube, k8s-openapi | Kubeconfig loading, cluster catalog, sessions. No GUI code |
| `plancia-ui` | iced | Theme and reusable widgets. No Kubernetes types |
| `plancia-helm`, `plancia-argocd`, `plancia-automation` | plancia-core | Stubs for milestones M5, M6 and M7 |
| `plancia` | all of the above | The application; the only place core and UI meet |

## Development

```bash
cargo fmt --all --check
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

The tests need no cluster: kubeconfigs are synthetic fixtures, the connected
path runs against a small fake API server on a local port, and the UI tests
use iced's headless simulator. The UI tests also write pictures of each
screen to `target/snapshots/`. Set `ICED_TEST_BACKEND=tiny-skia` to run them
without a GPU.

Develop widgets without a cluster in the gallery:

```bash
cargo run -p plancia-ui --example gallery
```

`PLANCIA_TRACE=1` prints startup timings (first frame, connected, namespaces
loaded) to stderr. Building with `--features screenshot` and setting
`PLANCIA_SCREENSHOT=file.png` saves a picture of the window once the first
cluster tab has loaded, then exits.

## Licence

GPL-3.0-only; see [LICENSE](LICENSE). The bundled fonts and icons keep their
own licences, listed in [assets/README.md](assets/README.md).
