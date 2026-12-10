# Orbit shell integration for Bash (OSC 133 + OSC 633;P CWD)
# Chains existing PROMPT_COMMAND, PS1 (starship/oh-my-posh/custom), PS0 and DEBUG traps.

if [ -n "${__ORBIT_SHELL_INTEGRATION_LOADED:-}" ]; then
    return 0 2>/dev/null || exit 0
fi

case "$-" in
    *i*) ;;
    *) return 0 2>/dev/null || exit 0 ;;
esac

__ORBIT_SHELL_INTEGRATION_LOADED=1
__orbit_in_command=0
__orbit_at_prompt=0
__orbit_last_hist_num=""
__orbit_start_us=""

__orbit_escape() {
    local s="$1"
    s="${s//\\/\\x5c}"
    s="${s//;/\\x3b}"
    s="${s//$'\n'/\\x0a}"
    s="${s//$'\r'/\\x0d}"
    __orbit_escaped="$s"
}

__orbit_capture_command() {
    local cmd=""
    local hist_line=""
    hist_line="$(HISTTIMEFORMAT='' builtin history 1 2>/dev/null || true)"
    if [ -n "$hist_line" ]; then
        local trimmed="${hist_line#"${hist_line%%[![:space:]]*}"}"
        local num="${trimmed%%[[:space:]]*}"
        local rest="${trimmed#"$num"}"
        rest="${rest#"${rest%%[![:space:]]*}"}"
        if [ -n "$num" ] && [ "$num" != "$__orbit_last_hist_num" ] && [ -n "$rest" ]; then
            __orbit_last_hist_num="$num"
            cmd="$rest"
        fi
    fi

    if [ -z "$cmd" ]; then
        cmd="${BASH_COMMAND:-}"
    fi
    __orbit_captured_cmd="$cmd"
}

__orbit_ps0_emit() {
    local cmd=""
    local hist_line=""
    hist_line="$(HISTTIMEFORMAT='' builtin history 1 2>/dev/null || true)"
    if [ -n "$hist_line" ]; then
        local trimmed="${hist_line#"${hist_line%%[![:space:]]*}"}"
        local num="${trimmed%%[[:space:]]*}"
        local rest="${trimmed#"$num"}"
        rest="${rest#"${rest%%[![:space:]]*}"}"
        if [ -n "$num" ] && [ "$num" != "$__orbit_last_hist_num" ] && [ -n "$rest" ]; then
            cmd="$rest"
        fi
    fi

    if [ -n "$cmd" ]; then
        __orbit_escape "$cmd"
        printf '\033]133;E;%s\007\033]133;C\007' "$__orbit_escaped"
    else
        printf '\033]133;C\007'
    fi
}

__orbit_precmd_start() {
    local __orbit_exit=$?
    __orbit_at_prompt=0

    if [ "$__orbit_in_command" = "1" ]; then
        local __orbit_start_us="${__orbit_start_us//./}"
        local __orbit_end_us="${EPOCHREALTIME:-}"
        __orbit_end_us="${__orbit_end_us//./}"
        if [[ "$__orbit_start_us" =~ ^[0-9]+$ && "$__orbit_end_us" =~ ^[0-9]+$ ]]; then
            local __orbit_duration_us=$((__orbit_end_us - __orbit_start_us))
            if (( __orbit_duration_us >= 0 )); then
                printf '\033]133;D;%d;dur_us=%s\007' "$__orbit_exit" "$__orbit_duration_us"
            else
                printf '\033]133;D;%d\007' "$__orbit_exit"
            fi
        else
            printf '\033]133;D;%d\007' "$__orbit_exit"
        fi
        __orbit_in_command=0
        __orbit_start_us=""
    fi

    return "$__orbit_exit"
}

__orbit_precmd_end() {
    local __orbit_exit=$?

    __orbit_escape "$PWD"
    printf '\033]633;P;Cwd=%s\007' "$__orbit_escaped"

    # Re-wrap PS1 if not already wrapped (preserves starship/oh-my-posh/custom prompts)
    case "${PS1:-}" in
        *']133;A'*) ;;
        *)
            PS1="\[\033]133;A\007\]${PS1}\[\033]133;B\007\]"
            ;;
    esac

    # Keep history number synchronized so the next command is accurately extracted
    local hist_line=""
    hist_line="$(HISTTIMEFORMAT='' builtin history 1 2>/dev/null || true)"
    if [ -n "$hist_line" ]; then
        local trimmed="${hist_line#"${hist_line%%[![:space:]]*}"}"
        __orbit_last_hist_num="${trimmed%%[[:space:]]*}"
    fi

    __orbit_at_prompt=1
    return "$__orbit_exit"
}

# Chain into PROMPT_COMMAND without overwriting existing string or array hooks
if [[ "$(declare -p PROMPT_COMMAND 2>/dev/null || true)" == "declare -a"* ]]; then
    PROMPT_COMMAND=(__orbit_precmd_start "${PROMPT_COMMAND[@]}" __orbit_precmd_end)
elif [ -n "${PROMPT_COMMAND:-}" ]; then
    PROMPT_COMMAND="__orbit_precmd_start"$'\n'"${PROMPT_COMMAND}"$'\n'"__orbit_precmd_end"
else
    PROMPT_COMMAND="__orbit_precmd_start"$'\n'"__orbit_precmd_end"
fi

# Prefer PS0 on Bash 4.4+ (handles subshells like `(exit 42)` and avoids DEBUG trap conflicts);
# fall back to chained DEBUG trap on older Bash (e.g. Bash 3.2).
if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )) && shopt -q promptvars; then
    if [ -n "${EPOCHREALTIME:-}" ]; then
        PS0="${PS0:-}"'${__orbit_in_command:$((__orbit_in_command=1, __orbit_start_us=${EPOCHREALTIME/./})):0}$(__orbit_ps0_emit)'
    else
        PS0="${PS0:-}"'${__orbit_in_command:$((__orbit_in_command=1)):0}$(__orbit_ps0_emit)'
    fi
else
    __orbit_orig_debug_trap=""
    __orbit_raw_debug_trap="$(trap -p DEBUG 2>/dev/null || true)"
    if [ -n "$__orbit_raw_debug_trap" ]; then
        __orbit_orig_debug_trap="${__orbit_raw_debug_trap#trap -- \'}"
        __orbit_orig_debug_trap="${__orbit_orig_debug_trap%\' DEBUG}"
        __orbit_orig_debug_trap="${__orbit_orig_debug_trap//\'\\\'\'/\'}"
    fi
    unset __orbit_raw_debug_trap

    __orbit_preexec() {
        if [ -n "${COMP_LINE:-}" ]; then
            return 0
        fi

        if [ "$__orbit_at_prompt" = "1" ]; then
            case "${BASH_COMMAND:-}" in
                __orbit_precmd_start*|__orbit_precmd_end*)
                    return 0
                    ;;
            esac
            __orbit_at_prompt=0
            __orbit_in_command=1
            __orbit_start_us="${EPOCHREALTIME:-}"
            __orbit_capture_command
            __orbit_escape "$__orbit_captured_cmd"
            printf '\033]133;E;%s\007\033]133;C\007' "$__orbit_escaped"
        fi

        if [ -n "$__orbit_orig_debug_trap" ]; then
            eval "$__orbit_orig_debug_trap"
        fi
    }

    trap '__orbit_preexec' DEBUG
fi
