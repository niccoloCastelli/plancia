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
| `pod` | no | `pod`: what the temporary pod gets besides image and command. `debug`: the environment of the debug container. See below |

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
a `type` (`string`, the default, `text`, `number`, `boolean` or `choice`),
a `description`, a `default`, and for a `choice` its `choices`.

A `text` is a string of several lines, such as a query or a script: the
question shows a field where Enter starts a new line, and the Run button
runs. Give it a word of its own in a `command` written as a list, and it
reaches the program as typed, with its line ends, quotes and `$`: no
shell reads it. In a command written as one line `sh -c` reads it, so
keep a `text` out of those.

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
| `resources` | `requests` and `limits` of the container, as Kubernetes writes them: `cpu: 250m`, `memory: 256Mi` |
| `volumes` | What the container finds mounted. See below |

Each entry of `volumes` says where it is mounted and what it is, in one
place (a Pod writes these apart, as `volumes` and `volumeMounts`):

| Field | Needed | What it is |
| --- | --- | --- |
| `mountPath` | yes | Where the container finds it, a path from the root |
| `name` | no | Its name in the pod; `volume-1`, `volume-2`... when left out |
| `readOnly` | no | `true` mounts it for reading only |
| `subPath` | no | Only this path inside the volume |
| `persistentVolumeClaim` | one of these five | The name of a claim in the pod's namespace |
| `configMap` | | The name of a ConfigMap: its keys are files |
| `secret` | | The name of a Secret: its keys are files |
| `emptyDir` | | `true`: an empty folder that goes with the pod |
| `hostPath` | | A folder of the node the pod runs on |

What is checked when the file is read:

- `pod` is only for `mode: pod` and `mode: debug`, and a debug container
  takes only `env` and `envFrom` (see below).
- An amount under `resources` is a quantity: a number, with a unit such
  as `m`, `Mi` or `Gi` where it has one.
- A volume has a `mountPath` from the root and exactly one of the five
  things it can be; no two volumes share a name or a `mountPath`. A
  `hostPath` is a path from the root.
- A text with `{{ ... }}` in it is checked again when it is filled in,
  before the run.
- `serviceAccount` and `nodeName`, when given, are not empty.
- A variable's name is not empty and has no spaces and no `=`; no two
  variables share a name.
- A variable has a `value` or a `valueFrom`, not both. A `valueFrom` names
  exactly one of `secretKeyRef` and `configMapKeyRef`, with a `name` and a
  `key`.
- An entry of `envFrom` names exactly one of `secretRef` and
  `configMapRef`, with a `name`.

Whether the service account, the Secret, the ConfigMap, the claim or the
node exist is the cluster's to say: a pod that cannot start fails the run with the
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

```yaml
name: Back up the data of a StatefulSet
description: Copy the first replica's volume to the backup bucket
appliesTo: [StatefulSet]
mode: pod
image: restic/restic:0.17.3
params:
  - name: memory
    default: 1Gi
command: [restic, backup, /data]
destructive: true
pod:
  resources:
    requests: { cpu: 250m, memory: 256Mi }
    limits: { memory: "{{ params.memory }}" }
  envFrom:
    - secretRef: { name: restic-repository }
  volumes:
    - mountPath: /data
      readOnly: true
      persistentVolumeClaim: "data-{{ resource.name }}-0"
    - mountPath: /etc/restic
      configMap: restic-settings
    - mountPath: /tmp
      emptyDir: true
```

## Debug container options

A debug container joins a Pod that exists, so the service account, the
node and the volumes are that Pod's already, and Kubernetes gives a debug
container no resources of its own. With `mode: debug`, `pod` takes `env`
and `envFrom`, written and checked as above; any other field under `pod`
is refused with the reason.

```yaml
name: Query the database from a debug container
appliesTo: [Pod]
matchLabels: { app.kubernetes.io/name: postgresql }
mode: debug
image: postgres:17
command: [psql, -c, "select version()"]
pod:
  env:
    - name: PGHOST
      value: localhost
    - name: PGUSER
      value: postgres
    - name: PGPASSWORD
      valueFrom:
        secretKeyRef: { name: db-credentials, key: password }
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
  runs end. Settings has the number under Automations (1, 2, 4, 8 or 16;
  `automation-runs` in `settings.toml`, from 1 to 16), and a change
  applies to what is running: more start at once, or no new one starts
  until enough have ended.
- A run that fails, or a resource the command cannot be worked out for,
  does not stop the others.
- The Runs view lists them under one head with the summary, for example
  "5 succeeded, 1 failed, 2 running", and a notice says the summary when
  all are over. "Stop all" stops the runs and gives up those that wait.
- "Run again" on the head runs the automation again on the same
  resources, after the same question; on one of its lines, on that
  resource alone. The resources are the ones recorded with the runs, so
  it works on another day too. A run recorded by an older Plancia has no
  resource to run again on: its button is disabled and says why when the
  pointer rests on it.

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
name: SQL query
description: Run a query on the read-only service of the database
mode: pod
image: postgres:17
namespace: shop
params:
  - name: query
    type: text
    description: The SQL to run
  - name: database
    default: shop
command: [psql, --no-psqlrc, "--dbname={{ params.database }}", "--command={{ params.query }}"]
pod:
  env:
    - name: PGHOST
      value: db-ro
    - name: PGUSER
      valueFrom:
        secretKeyRef: { name: db-credentials, key: username }
    - name: PGPASSWORD
      valueFrom:
        secretKeyRef: { name: db-credentials, key: password }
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
