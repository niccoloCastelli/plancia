#!/bin/sh
# Checks Plancia against the performance budget of docs/spec.md
# ("Measurements"), on a cluster of 5,000 pods of which 50 change every
# second, served by the fake API server of the test suite:
#
#   window visible     the first frame, from the start of the program
#   first list         5,000 pods listed and live, from the start
#   memory             resident, a few seconds after the list is up
#
# It needs a display (CI runs it under xvfb with the software renderer).
# The limits are the targets for 1.0; a slower machine can widen the two
# times with PLANCIA_BUDGET_FIRST_FRAME_MS and PLANCIA_BUDGET_LIST_MS, and
# PLANCIA_BUDGET_MEMORY_MB sets the third. Exits 1 when one is exceeded.
set -eu

first_frame_budget=${PLANCIA_BUDGET_FIRST_FRAME_MS:-300}
list_budget=${PLANCIA_BUDGET_LIST_MS:-1500}
memory_budget=${PLANCIA_BUDGET_MEMORY_MB:-150}
pods=${PLANCIA_BUDGET_PODS:-5000}

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
cargo build --release --locked -p plancia --features screenshot
cargo build --release --locked -p plancia-core --example fake_cluster

work=$(mktemp -d)
cluster_pid=
cleanup() {
    [ -n "$cluster_pid" ] && kill "$cluster_pid" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM

target/release/examples/fake_cluster --pods "$pods" --churn 50 > "$work/cluster.log" 2>&1 &
cluster_pid=$!
tries=0
until grep -q '^KUBECONFIG=' "$work/cluster.log"; do
    tries=$((tries + 1))
    if [ "$tries" -gt 100 ]; then
        echo "budget: the fake cluster did not start" >&2
        cat "$work/cluster.log" >&2
        exit 1
    fi
    sleep 0.1
done
kubeconfig=$(sed -n 's/^KUBECONFIG=//p' "$work/cluster.log")

# The app opens the list of pods, waits five seconds, says how much
# memory it holds and ends. Its settings go to a folder of this run.
KUBECONFIG="$kubeconfig" XDG_CONFIG_HOME="$work/config" PLANCIA_TRACE=1 \
    PLANCIA_SHOW=workloads/pods PLANCIA_MEMORY=5 \
    timeout 120 target/release/plancia --context fake > "$work/app.log" 2>&1 || {
    echo "budget: the app did not finish" >&2
    cat "$work/app.log" >&2
    exit 1
}

# "trace: first frame 123.4ms" -> 123 (a Rust duration: ns, µs, ms or s).
millis() {
    sed -n "s/^trace: $1 //p" "$work/app.log" | head -n 1 | awk '
        /ns$/ { sub(/ns$/, ""); printf "%d", $0 / 1000000; next }
        /µs$/ { sub(/µs$/, ""); printf "%d", $0 / 1000; next }
        /ms$/ { sub(/ms$/, ""); printf "%d", $0; next }
        /s$/  { sub(/s$/, "");  printf "%d", $0 * 1000; next }'
}
first_frame=$(millis "first frame")
list=$(millis "list live")
memory=$(sed -n 's/^memory: \([0-9]*\) MB resident.*/\1/p' "$work/app.log" | head -n 1)

if [ -z "$first_frame" ] || [ -z "$list" ] || [ -z "$memory" ]; then
    echo "budget: the app did not report every figure" >&2
    cat "$work/app.log" >&2
    exit 1
fi

failed=0
check() {
    if [ "$2" -le "$3" ]; then verdict=ok; else verdict=OVER; failed=1; fi
    printf '%-28s %6s %-3s  budget %6s %-3s  %s\n' "$1" "$2" "$4" "$3" "$4" "$verdict"
}
echo "Plancia performance budget, $pods pods:"
check "window visible" "$first_frame" "$first_frame_budget" ms
check "first list, from the start" "$list" "$list_budget" ms
check "memory, resident" "$memory" "$memory_budget" MB
exit "$failed"
