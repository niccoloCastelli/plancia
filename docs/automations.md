# Automations: the YAML format

An automation is one YAML file: a saved command, what it runs on, how it
runs and what it asks first. This page lists every field. The examples
here are read by the tests of `plancia-automation`, so they are valid as
written.

Files live in `~/.config/plancia/automations/` (every cluster) and in
`~/.config/plancia/automations/clusters/<context>/` (one cluster). A file
with a mistake is listed in the library with what is wrong, and is not
offered anywhere until it is fixed.

## Fields

| Field | Needed | What it is |
| --- | --- | --- |
| `name` | yes | The name in the library, in the menus and in the history |
| `description` | no | One line shown in the library and before a run |
| `appliesTo` | no | The kinds it runs on, for example `[Pod]` or `[Deployment, StatefulSet]`. Left out, it needs no resource and runs from the library |
| `matchLabels` | no | Only resources with these labels |
| `mode` | yes | `local`, `exec`, `pod` or `debug`: see the run modes |
| `command` | yes | A list of words, or one line that `sh -c` runs |
| `params` | no | Values asked for before it runs |
| `interactive` | no | `true` gives the command a terminal that takes what is typed |
| `destructive` | no | `true` always asks first, showing the command as it will run |
| `image` | `pod`, `debug` | The image of the temporary pod or of the debug container |
| `container` | no | `exec`, `debug`: the container to run in or to debug. Left out: the pod's only one, or asked for when it has several |
| `namespace` | no | `pod` without a resource: where the temporary pod goes (`default` when left out). With a resource it goes to the resource's namespace |
| `pod` | no | `pod` only: what the temporary pod gets besides image and command. See below |

A field that is not in this table is refused, with its name.

### Run modes

| `mode` | Where the command runs | Needs |
| --- | --- | --- |
| `local` | On this computer, with `KUBECONFIG` pointing at the cluster and at the namespace of the resource | |
| `exec` | In a container of the selected Pod | `appliesTo: [Pod]` |
| `pod` | In a temporary Pod, started from `image` and removed when the run ends | `image` |
| `debug` | In an ephemeral container added to the selected Pod | `appliesTo: [Pod]`, `image` |

### Parameters

Each entry of `params` has a `name` (letters, digits and `_`), and may have
a `type` (`string`, the default, `number`, `boolean` or `choice`), a
`description`, a `default`, and for a `choice` its `choices`.

### What a text can use

The command, `image`, `container`, `namespace`, the defaults of the
parameters and the texts under `pod` can name these between `{{` and `}}`:

| Name | Value |
| --- | --- |
| `params.<name>` | The value given for that parameter (not in a default) |
| `resource.name`, `resource.namespace`, `resource.kind` | The selected resource |
| `resource.container` | The chosen container, or the pod's first |
| `resource.labels.<key>` | A label of the resource, empty when it has none |
| `cluster.context` | The kubeconfig context of the cluster |

A name that does not exist is refused when the file is read.

## Temporary pod options

Under `pod`, an automation with `mode: pod` can say more about the pod it
starts. Every field may be left out, and without `pod` the pod is what it
always was: one container with the image and the command,
`restartPolicy: Never`, the namespace's default service account and
whatever node the scheduler picks.

| Field | What it is |
| --- | --- |
| `serviceAccount` | The service account the pod runs as. `serviceAccountName` is read too |
| `env` | Environment variables. Each has a `name` and either a `value`, or a `valueFrom` with a `secretKeyRef` or a `configMapKeyRef` (`name` and `key`), written as Kubernetes writes them |
| `envFrom` | Every key of a Secret (`secretRef: { name }`) or of a ConfigMap (`configMapRef: { name }`) as variables, with an optional `prefix` |
| `nodeName` | The node to run on, by name. The scheduler is not asked, so taints and free room are not looked at |
| `nodeSelector` | Labels a node must have for the pod to be scheduled on it |

What is checked when the file is read:

- `pod` is only for `mode: pod`.
- `serviceAccount` and `nodeName`, when given, are not empty.
- A variable's name is not empty and has no spaces and no `=`; no two
  variables share a name.
- A variable has a `value` or a `valueFrom`, not both. A `valueFrom` names
  exactly one of `secretKeyRef` and `configMapKeyRef`, with a `name` and a
  `key`.
- An entry of `envFrom` names exactly one of `secretRef` and
  `configMapRef`, with a `name`.

Whether the service account, the Secret, the ConfigMap or the node exist is
the cluster's to say: a pod that cannot start fails the run with the
cluster's reason, and is removed. A Secret's values never pass through
Plancia: the pod refers to the Secret, and the kubelet fills the variables
in. Values written under `value` are in the file as plain text, so keep
passwords in a Secret.

```yaml
name: Database migration
description: Run the migrations of a release against the shop database
mode: pod
image: ghcr.io/example/shop-migrate:{{ params.version }}
namespace: shop
params:
  - name: version
    default: "1.4.0"
command: [migrate, up]
destructive: true
pod:
  serviceAccount: migrator
  env:
    - name: PGHOST
      value: db.shop.svc
    - name: PGPORT
      value: 5432
    - name: PGPASSWORD
      valueFrom:
        secretKeyRef: { name: db-credentials, key: password }
    - name: LOG_LEVEL
      valueFrom:
        configMapKeyRef: { name: shop-settings, key: logLevel }
  envFrom:
    - secretRef: { name: migrate-secrets }
    - configMapRef: { name: migrate-settings }
      prefix: APP_
```

```yaml
name: Disk usage of a node
description: What fills the disk of the node, seen from a pod on it
appliesTo: [Node]
mode: pod
image: busybox:1.36
namespace: kube-system
command: "df -h"
pod:
  nodeName: "{{ resource.name }}"
```

```yaml
name: Network tools
description: A shell with network tools on an amd64 node
mode: pod
image: nicolaka/netshoot:v0.13
command: [bash]
interactive: true
pod:
  nodeSelector:
    kubernetes.io/arch: amd64
```

## Running on several resources

Select several rows of a list (Ctrl or Shift with a press, Ctrl+A) and
open the menu: it offers the automations that apply to every selected
resource, by kind and by `matchLabels`. Nothing in the file changes for
this.

- The question before the run names the resources and shows the command
  for the first. It is always asked on several resources, also for an
  automation that asks nothing on one.
- A value left as it is offered is worked out for each resource, so a
  default of `/tmp/{{ resource.name }}.sql` is a different file for each.
  A value you change is the same for all.
- Each resource gets a run of its own, with its own terminal and its own
  record in the history. Four run at a time; the others wait and start as
  runs end.
- A run that fails, or a resource the command cannot be worked out for,
  does not stop the others.
- The Runs view lists them under one head with the summary, for example
  "5 succeeded, 1 failed, 2 running", and a notice says the summary when
  all are over. "Stop all" stops the runs and gives up those that wait.

## More examples

```yaml
name: Postgres shell
appliesTo: [Pod]
matchLabels: { app.kubernetes.io/name: postgresql }
mode: exec
params:
  - name: database
    default: postgres
command: ["psql", "-U", "postgres", "{{ params.database }}"]
interactive: true
```

```yaml
name: Tail the logs
description: The last lines of every pod of the workload, with kubectl
appliesTo: [Deployment, StatefulSet, DaemonSet]
mode: local
params:
  - name: lines
    type: number
    default: "100"
command: "kubectl logs {{ resource.kind }}/{{ resource.name }} --all-containers --tail {{ params.lines }}"
```

```yaml
name: Processes of a distroless pod
appliesTo: [Pod]
mode: debug
image: busybox:1.36
command: [ps, aux]
```
