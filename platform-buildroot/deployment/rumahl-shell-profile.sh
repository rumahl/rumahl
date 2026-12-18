# rumahl OS shell profile: colours, editable prompt and rumahl command help.
export TERM="${TERM:-xterm-256color}"
export COLORTERM="${COLORTERM:-truecolor}"
export CLICOLOR=1
export LS_COLORS="${LS_COLORS:-di=1;34:ln=1;36:so=1;35:pi=33:ex=1;32:bd=1;33:cd=1;33:*.tar=1;31:*.gz=1;31:*.zip=1;31:*.png=1;35:*.jpg=1;35:*.webp=1;35:*.svg=1;35:}"
if [ -t 1 ]; then
    esc="$(printf '\033')"
    PS1="${esc}[1;32m\\u@\\h${esc}[0m:${esc}[1;34m\\w${esc}[0m\\$ "
fi
# The native shell's help lists the rumahl OS command line as well.
help() {
    /usr/bin/rumahl help "$@"
}
