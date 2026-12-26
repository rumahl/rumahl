# Real-hardware acceptance (x86-64 UEFI)

This checklist validates the disk image on a physical mini-PC before further
image work (A/B updates, Secure Boot, PCR policy). Record only public evidence;
never copy passwords, session cookies or TPM secrets into a report.

## Artifacts

- Image: `images/rumahl-disk.img` from the `rumahl_x86_64_uefi_defconfig` build.
- Record: image SHA-256, source commit, shell build ID, device model and UEFI
  firmware version.
- The image is built with a **development package trust store** unless a
  release trust store was supplied; do not treat it as a release artifact.

## Prerequisites

- x86-64 mini-PC with UEFI boot. Disable Secure Boot for this image; GRUB and
  the kernel are not signed yet.
- Wired LAN with DHCP. TPM 2.0 is optional (the secret store stays disabled
  without it).
- A browser on the same network for the web setup panel.
- HDMI monitor and USB keyboard (or a serial console) for the optional Linux
  console login check; neither serial console nor console wizard is required
  for setup.

## Flash

Flash a USB SSD/stick or the internal disk. This erases the whole device:

```sh
sudo platform-buildroot/image/flash.sh \
  <build>/images/rumahl-disk.img /dev/sdX --grow
```

The image contains a 20 GiB data partition; on a larger disk the boot service
`rumahl-grow-data.service` expands the partition and filesystem automatically.
`--grow` remains an optional host-side resize before first boot. Boot the
mini-PC from the device in UEFI mode.

## First boot and web setup

The device bootstraps persistent directories, the device CA
(`/var/lib/rumahl-ca`), an initial TLS certificate, a TPM-sealed secret-store key
at `0x81000001` when a TPM exists, and starts Avahi and iwd (if wireless
hardware exists). It does not require a console login and does not run a console
wizard. Instead, the web panel opens the setup page automatically at
`https://<device-address>/` (or `/setup`).

Open the printed device address in a browser, then enter:

- administrator username and display name;
- device name (used on the local network, e.g. `<name>.local`);
- administrator password and confirmation (at least 15 characters);
- a separate recovery password and confirmation (at least 15 characters).

Submitting the form creates the first local account, writes the independent
recovery verifier to the persistent data volume, marks the device provisioned and
restarts it automatically. After the restart the normal sign-in screen appears.
The setup page never shows passwords again and never writes them to logs.

The first-boot bootstrap log is at `/var/log/rumahl-first-boot.log`; the
reachable addresses are printed on the local/serial console and listed by the
web setup page. Before provisioning, the runtime banner (`/run/rumahl/issue`,
bind-mounted over `/etc/issue`) shows „rumahl OS einrichten / Set up rumahl OS“
with the HTTPS addresses and no Linux login prompt; the getty login prompts only
start after `.provisioned` exists. Boot does not wait for absent TPM devices. For unattended development
images only, `first-boot.env` can carry `FIRST_BOOT_PASSWORD`; a real device must
omit it.

The kernel includes VT/framebuffer-console and keyboard support, GRUB makes the
local display the primary console while keeping serial output available, and
`getty@tty1` is enabled. The administrator account chosen in web setup is also
usable at the Linux console login with the same password: the boot-time
`rumahl-linux-auth.service` provisions the persistent shadow entry and owns the
account's `/user/<name>` home.

## Host-side checks

From a laptop on the same network, copy the device CA from the console
(`cat /var/lib/rumahl-ca/ca.pem` as the admin) and run:

```sh
python3 tests/e2e/hardware/check.py --origin https://<device-ip> --ca ca.pem \
  --username <admin>
```

For a first smoke test `--insecure` skips TLS verification; the script prints
the certificate SANs so the IP/host coverage can still be checked.

## Checklist

- [ ] UEFI boots the image from the target device.
- [ ] First-boot bootstrap completes; the log shows CA and TPM status.
- [ ] `https://<device-ip>/` redirects to the setup page and the page renders.
- [ ] Web setup accepts the administrator account, device name and recovery
      password, then restarts the device automatically.
- [ ] After the restart, `https://<device-ip>/` shows the sign-in page; the
      certificate includes the device IP and the configured host names.
- [ ] TPM sealing reports `provisioned at 0x81000001` (if TPM present).
- [ ] Admin login succeeds in the web shell; shell and Settings → This device
      show the addresses.
- [ ] The local display shows a console login without a serial cable, and the
      same administrator credentials sign in at the Linux `tty1` login.
- [ ] `/recovery` is reachable and signs in with the recovery password chosen
      during setup.
- [ ] `<device-name>.local` resolves from an mDNS-capable client (or use the
      IP).
- [ ] `/device-ca.pem` downloads the device CA certificate and the sign-in/setup
      pages link to it.
- [ ] A wired static/DHCP change in Settings → Network persists across a reboot
      (stored under `/var/lib/rumahl-host/network/` and published to
      `/run/systemd/network/`).
- [ ] Reboot: session and device data persist.
- [ ] Power loss: device boots again and data persists.
- [ ] Optional: install a signed app from the configured trust store and
      launch it; app data survives a reboot.
- [ ] Optional Wi-Fi: `iwctl station <device> connect <ssid>` or the
      `FIRST_BOOT_WIFI_*` development profile.

## Evidence to record

- Image SHA-256, commit, shell build ID.
- Device model, UEFI firmware version, TPM present/absent.
- Addresses shown on the console and by the check script.
- PASS/FAIL for every checklist item, plus the first-boot log if a step fails.

## Known limitations for this acceptance

- Secure Boot must stay disabled (unsigned boot chain).
- No installer, A/B slots or rollback; the whole disk is flashed.
- TPM sealing uses the owner hierarchy without a PCR/measured-boot policy.
- Avahi publishes the configured device name over mDNS; the name is applied
  from the persistent data volume at boot before Avahi starts.
- Wi-Fi association is managed by iwd while IP configuration (DHCPv4/v6 with
  hardware-bound client IDs) is handled by systemd-networkd (`20-wireless.network`);
  it has not been exercised on physical hardware here.
