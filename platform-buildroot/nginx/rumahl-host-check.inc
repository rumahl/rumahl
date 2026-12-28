# Reject unknown shell host names with a branded 421 page. Included inside
# locations because nginx only routes location-level errors through error_page.
if ($rumahl_shell_host_ok = 0) { return 421; }
