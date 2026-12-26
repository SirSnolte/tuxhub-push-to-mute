#!/bin/sh
# Helper of tuxhub-push-to-mute. It runs as root through pkexec and does only
# these fixed tasks; it takes no paths or other values from the caller:
#
#   helper input-access   install the udev rule that opens the input devices
#                         to every program of the user at the local seat,
#                         and the polkit policy that gives this dialog a
#                         clear text
#   helper remove         remove the rule, the policy and this helper again
set -eu
PATH=/usr/sbin:/usr/bin:/sbin:/bin
export PATH
umask 022

dir=/usr/local/libexec/tuxhub-push-to-mute
policy=/usr/share/polkit-1/actions/io.github.sirsnolte.tuxhub.push-to-mute.policy
rule=/etc/udev/rules.d/60-tuxhub-input.rules

if [ "$#" -ne 1 ]; then
    echo "usage: helper input-access | remove" >&2
    exit 2
fi

case "$1" in
input-access)
    mkdir -p /etc/udev/rules.d
    printf '%s\n' 'SUBSYSTEM=="input", KERNEL=="event*", TAG+="uaccess"' >"$rule.new"
    mv -f "$rule.new" "$rule"
    udevadm control --reload-rules
    udevadm trigger --subsystem-match=input --action=change
    # The policy only improves the text of the next dialog. A read-only /usr
    # (image-based systems) must not fail the setup itself.
    if mkdir -p "${policy%/*}" 2>/dev/null && cat >"$policy.new" 2>/dev/null <<'POLICY'
@POLICY@
POLICY
    then
        mv -f "$policy.new" "$policy" || rm -f "$policy.new"
    else
        rm -f "$policy.new" 2>/dev/null || true
    fi
    ;;
remove)
    rm -f "$rule"
    udevadm control --reload-rules
    udevadm trigger --subsystem-match=input --action=change
    rm -f "$policy" "$dir/helper"
    rmdir "$dir" 2>/dev/null || true
    ;;
*)
    echo "usage: helper input-access | remove" >&2
    exit 2
    ;;
esac
