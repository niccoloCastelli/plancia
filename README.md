<p align="center">
  <img src="assets/logo/plancia-app-icon-linux.svg" width="96" alt="Plancia logo">
</p>

<h1 align="center">Plancia</h1>

<p align="center">
  <b>The Kubernetes desktop app that opens before you finish the thought.</b><br>
  One native binary. No Electron, no webview, no waiting.
</p>

<p align="center">
  <a href="https://github.com/niccoloCastelli/plancia/releases/latest"><img src="https://img.shields.io/github/v/release/niccoloCastelli/plancia?color=4c8dff" alt="Latest release"></a>
  <a href="https://github.com/niccoloCastelli/plancia/actions/workflows/ci.yml"><img src="https://github.com/niccoloCastelli/plancia/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-GPL--3.0-blue" alt="Licence: GPL-3.0"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/guide.md">User guide</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="docs/development.md">Build it</a>
</p>

![A cluster's workloads in Plancia, with a Deployment opened into its pods](docs/screenshots/workloads.png)

Plancia is a desktop UI for Kubernetes in the spirit of OpenLens, written in
Rust. Point it at your kubeconfig and browse every cluster you have: live
tables, logs, shells, Helm, Argo CD and more, in a window that is on screen
in about 130 ms and stays near 110 MB of memory.

*Plancia* is Italian for a ship's bridge. Kubernetes is Greek for helmsman.
This is where the helmsman stands.

## Why you might like it

- **Fast.** Window up in about 130 ms, first list in half a second, 5,000
  live pods scrolling at 60 fps.
- **Everything is live.** Every kind your cluster serves, custom resources
  included, in tables that follow the cluster as it changes.
- **It tells you what is wrong.** Crash loops, OOM kills, Services with no
  endpoints and routes that lead nowhere are said in plain words, where
  you are already looking.
- **Safe by default.** Browsing only reads. Plancia changes a cluster only
  when you ask, and asks back before anything is deleted or moved.
- **Nothing to install in the cluster.** No agent, no account, no telemetry.
  Your kubeconfig is all it needs.

## A quick tour

### See the whole cluster at a glance

Health, capacity against requests, limits and real usage, and a list of
problems with the worst first.

![The overview of a cluster: health, capacity and problems](docs/screenshots/overview.png)

### Follow a problem to its cause

Open any row in place: a Deployment into its ReplicaSets, pods and
containers, a pod into the ConfigMaps, Secrets and node it uses. Then read
the logs of one container or of the whole workload, open a shell, browse
its files or forward a port, without leaving the window.

![Logs of a workload in the dock under the list](docs/screenshots/logs.png)

### Know where your traffic goes

Traffic paths draws every Ingress and Gateway API route down to the pods
behind it, and marks the link that is broken.

![Traffic paths: from an Ingress to its Services and pods, with broken links marked](docs/screenshots/traffic.png)

### Edit with the cluster's own schema

A YAML editor that knows the fields of every kind from the cluster itself,
completes them as you type, and lets the server validate before you apply.

![The YAML of a Deployment in the side panel](docs/screenshots/yaml.png)

### Helm and Argo CD, built in

Releases with their history, values and diffs between revisions; charts
installed and upgraded with a preview of what would change. Argo CD
Applications with sync, health, rollback and a rendered diff.

![Helm releases of a cluster](docs/screenshots/helm.png)

### Go anywhere with Ctrl+K

One palette for views, clusters, namespaces, resources, actions and your
own automations.

![The command palette](docs/screenshots/palette.png)

### And more

- **Access**: what a service account, a user or you may do, and which role
  grants it.
- **Automations**: your own commands as YAML files, run on one resource or
  fifty, with every run recorded.
- **Prometheus charts** for nodes, pods and workloads, found without a
  port-forward.
- **Fleet**: all your clusters side by side.
- **Saved views**, pinned resources, sortable and resizable columns, and a
  keyboard shortcut for nearly everything.

The [user guide](docs/guide.md) has the whole story.

## Install

Download the latest package from the
[releases page](https://github.com/niccoloCastelli/plancia/releases/latest):

| System | File | Install |
|---|---|---|
| Debian, Ubuntu | `.deb` | `sudo apt install ./plancia_*.deb` |
| Fedora, openSUSE | `.rpm` | `sudo dnf install ./plancia-*.rpm` |
| Any Linux | `.tar.gz` | Unpack, then `./install.sh` |
| macOS 11 or later | `.dmg` | Open it and drag Plancia to Applications |

The macOS app is not signed yet, so the first time you open it, allow it
under System Settings, Privacy & Security. The
[guide](docs/guide.md#installing) has the details.

Or build it yourself, with Rust 1.95 or newer:

```bash
cargo run --release
```

Plancia reads `KUBECONFIG` or `~/.kube/config`, the way `kubectl` does.

## Documentation

- [User guide](docs/guide.md): everything Plancia does and how.
- [Automations](docs/automations.md): the file format of your own commands.
- [Building and developing](docs/development.md): build options, packages,
  tests and project rules.
- [Specification and roadmap](docs/spec.md) and the [changelog](CHANGELOG.md).

## Licence

GPL-3.0-only; see [LICENSE](LICENSE). The bundled fonts and icons keep their
own licences, listed in [assets/README.md](assets/README.md).
