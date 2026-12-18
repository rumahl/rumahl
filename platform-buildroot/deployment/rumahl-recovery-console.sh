#!/bin/sh
# Root console for the dedicated boot Recovery Environment only.
if [ -r /run/rumahl/issue ]; then
    cat /run/rumahl/issue
fi
cd /system/root 2>/dev/null || cd /
exec /bin/sh -l
