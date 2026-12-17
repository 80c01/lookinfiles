#!/bin/sh
# A Jupyter bridge for tools/rust_diff/diff_ipynb_run.c, installed as the
# Python of the notebook's virtual environment (.venv/bin/python): run as
# python -c <script> [--list], it ignores the script. What it does is set by
# the harness in files beside it: "start" (how the kernel starts: ok, other
# (a kernel that is not Python), no-kernel, no-jupyter, no-jupyter-venv,
# exit, silent) and "list" (the installed kernels: ok, empty, no-jupyter,
# no-jupyter-venv, exited, silent). Each cell's code says what it does:
# out (one stream output), err (an error), result (an execute_result),
# clear (an output, clear_output, another), cwait (the same, clear_output
# waiting), slow (runs until interrupted or restarted), ask / pass (asks for
# a line, plain or a password, until the input comes), die (the kernel
# dies), exit (the bridge exits, a traceback on stderr), cmd (a "command"
# error, then done), abort (started then done "aborted"), bad (an output that is
# not JSON). The cells sent while one runs wait for it, and are aborted
# after an error. Everything only depends on the commands received.
here=$(dirname "$0")
emit() { printf '%s\n' "$1"; }

if [ "$3" = "--list" ]; then
    case $(cat "$here/list" 2>/dev/null) in
    empty) emit '{"ev": "kernels", "kernels": []}' ;;
    no-jupyter) emit '{"ev": "error", "code": "no-jupyter", "message": "jupyter_client is not installed"}' ;;
    no-jupyter-venv) emit '{"ev": "error", "code": "no-jupyter-venv", "message": "/srv/project/.venv"}' ;;
    exited) printf 'Traceback (most recent call last):\n  File "x"\nModuleNotFoundError: no module\n' >&2; exit 1 ;;
    silent) exit 0 ;;
    *) emit '{"ev": "kernels", "kernels": [{"name": "ir", "display_name": "R", "language": "R"}, {"name": "python3", "display_name": "Python 3 (ipykernel)", "language": "python"}, {"name": "julia", "display_name": "Julia 1.10", "language": "julia"}]}' ;;
    esac
    exit 0
fi

count=0
running=      # the cell running: "id:what", or empty
queue=        # the cells waiting: "id:what" separated by spaces

idle() { emit '{"ev": "status", "state": "idle"}'; }

stream() { # id text
    emit "{\"ev\": \"output\", \"id\": $1, \"json\": \"{\\\"name\\\": \\\"stdout\\\", \\\"output_type\\\": \\\"stream\\\", \\\"text\\\": \\\"$2\\\\n\\\"}\"}"
}

done_() { # id status
    emit "{\"ev\": \"done\", \"id\": $1, \"status\": \"$2\"}"
}

# Abort the cells waiting (after an error, a restart)
abort_queue() {
    for c in $queue; do done_ "${c%%:*}" aborted; done
    queue=
}

# Start the cell id:what
start_cell() {
    id=${1%%:*}
    what=${1#*:}
    count=$((count + 1))
    emit '{"ev": "status", "state": "busy"}'
    if [ "$what" = abort ]; then
        emit "{\"ev\": \"execute_input\", \"id\": $id, \"count\": $count}"
        done_ "$id" aborted
        idle
        return
    fi
    emit "{\"ev\": \"execute_input\", \"id\": $id, \"count\": $count}"
    case $what in
    err)
        emit "{\"ev\": \"output\", \"id\": $id, \"json\": \"{\\\"ename\\\": \\\"ValueError\\\", \\\"evalue\\\": \\\"bad $count\\\", \\\"output_type\\\": \\\"error\\\", \\\"traceback\\\": [\\\"ValueError: bad\\\"]}\"}"
        done_ "$id" error
        abort_queue
        idle ;;
    result)
        emit "{\"ev\": \"output\", \"id\": $id, \"json\": \"{\\\"data\\\": {\\\"text/plain\\\": \\\"$count\\\"}, \\\"execution_count\\\": $count, \\\"metadata\\\": {}, \\\"output_type\\\": \\\"execute_result\\\"}\"}"
        done_ "$id" ok
        idle ;;
    clear|cwait)
        stream "$id" "first"
        if [ "$what" = cwait ]; then wait=true; else wait=false; fi
        emit "{\"ev\": \"clear_output\", \"id\": $id, \"wait\": $wait}"
        stream "$id" "second"
        done_ "$id" ok
        idle ;;
    slow)
        stream "$id" "working"
        running=$1 ;;
    ask)
        emit '{"ev": "input_request", "prompt": "Name: ", "password": false}'
        running=$1 ;;
    pass)
        emit '{"ev": "input_request", "prompt": "", "password": true}'
        running=$1 ;;
    die)
        emit '{"ev": "status", "state": "dead"}'
        running=$1 ;;
    exit)
        printf 'Traceback (most recent call last):\n  File "bridge"\nRuntimeError: the bridge stops\n' >&2
        exit 2 ;;
    cmd)
        emit '{"ev": "error", "code": "command", "message": "could not run that"}'
        done_ "$id" ok
        idle ;;
    bad)
        emit "{\"ev\": \"output\", \"id\": $id, \"json\": \"not json\"}"
        done_ "$id" ok
        idle ;;
    *)
        stream "$id" "out $count"
        done_ "$id" ok
        idle ;;
    esac
}

# The cell running ended: the next one waiting starts
next() {
    running=
    while [ -z "$running" ] && [ -n "$queue" ]; do
        set -- $queue
        first=$1
        shift
        queue=$*
        start_cell "$first"
    done
}

while IFS= read -r line; do
    case $line in
    *'"op": "start"'*)
        case $(cat "$here/start" 2>/dev/null) in
        no-kernel) emit '{"ev": "status", "state": "starting"}'
                   emit '{"ev": "error", "code": "no-kernel", "message": "No such kernel named python3"}' ;;
        no-jupyter) emit '{"ev": "error", "code": "no-jupyter", "message": "jupyter_client is not installed"}' ;;
        no-jupyter-venv) emit '{"ev": "error", "code": "no-jupyter-venv", "message": "/srv/project/.venv"}' ;;
        exit) printf 'Traceback (most recent call last):\nImportError: no jupyter\n' >&2; exit 1 ;;
        silent) ;;
        other) emit '{"ev": "status", "state": "starting"}'
               emit '{"ev": "started", "kernelspec": "{\"display_name\": \"R\", \"language\": \"R\", \"name\": \"ir\"}", "language_info": "{\"name\": \"R\"}", "display": "R", "python": "", "env": ""}'
               idle ;;
        *) emit '{"ev": "status", "state": "starting"}'
           emit '{"ev": "started", "kernelspec": "{\"display_name\": \"Python 3 (ipykernel)\", \"language\": \"python\", \"name\": \"python3\"}", "language_info": "{\"file_extension\": \".py\", \"name\": \"python\"}", "display": "Python 3 (ipykernel)", "python": "~/project/.venv/bin/python", "env": "project/.venv"}'
           idle ;;
        esac ;;
    *'"op": "execute"'*)
        id=$(printf '%s' "$line" | sed -n 's/.*"id": \([0-9]*\).*/\1/p')
        what=$(printf '%s' "$line" | sed -n 's/.*"code": "\([a-z]*\).*/\1/p')
        if [ -n "$running" ]; then
            queue="$queue $id:$what"
        else
            start_cell "$id:$what"
        fi ;;
    *'"op": "interrupt"'*)
        if [ -n "$running" ]; then
            id=${running%%:*}
            emit "{\"ev\": \"output\", \"id\": $id, \"json\": \"{\\\"ename\\\": \\\"KeyboardInterrupt\\\", \\\"evalue\\\": \\\"\\\", \\\"output_type\\\": \\\"error\\\", \\\"traceback\\\": [\\\"KeyboardInterrupt\\\"]}\"}"
            done_ "$id" error
            abort_queue
            running=
            idle
        fi ;;
    *'"op": "input"'*)
        case $running in
        *:ask|*:pass)
            id=${running%%:*}
            stream "$id" "got a line"
            done_ "$id" ok
            idle
            next ;;
        esac ;;
    *'"op": "restart"'*)
        if [ -n "$running" ]; then done_ "${running%%:*}" aborted; fi
        abort_queue
        running=
        emit '{"ev": "restarted"}'
        emit '{"ev": "status", "state": "starting"}'
        idle ;;
    *'"op": "complete"'*)
        id=$(printf '%s' "$line" | sed -n 's/.*"id": \([0-9]*\).*/\1/p')
        emit "{\"ev\": \"complete\", \"id\": $id, \"matches\": [], \"kinds\": [], \"start\": 0, \"end\": 0}" ;;
    esac
done
