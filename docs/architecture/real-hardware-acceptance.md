# Real-hardware acceptance (x86-64 UEFI)

This checklist validates the disk image on a physical mini-PC before further
image work (A/B updates, Secure Boot, PCR policy). Record only public evidence;
never copy passwords, session cookies or TPM secrets into a report.

## Artifacts

- Image: `images/rumahl-disk.img` from the `rumahl_x86_64_uefi_defconfig` build.
- Record: image SHA-256, source commit, shell build ID, device model and UEFI
  firmware version.
- Release builds include the official publisher keys from
  `platform-buildroot/deployment/package-trust-store.json`; a development
  build may override them with `--trust-store`. Record which trust store was
  used.

## Prerequisites

- x86-64 mini-PC with UEFI boot. Disable Secure Boot for this image; GRUB and
  the kernel are not signed yet.
- Wired LAN with DHCP. TPM 2.0 is optional (the secret store stays disabled
  without it).
- HDMI monitor and USB keyboard, or a serial console. The first-boot wizard
  uses `/dev/console`.

## Flash

Flash a USB SSD/stick or the internal disk. This erases the whole device:

```sh
sudo platform-buildroot/image/flash.sh \
  <build>/images/rumahl-disk.img /dev/sdX --grow
```

`--grow` expands the 8 GiB data partition to fill the device. Boot the mini-PC
from the device in UEFI mode.

## First boot

The device does **not** block the console with an interactive wizard. The
first-boot unit creates the data directories, device CA, certificate and the
TPM-sealed secret-store key when a TPM exists, then the console and login page
show the setup URL. Setup runs in the browser:

- create the first administrator (minimum 6 characters); it becomes the owner;
- review the automatically assigned network address, gateway and DNS;
- name the device;
- the browser signs in automatically and starts the first-run welcome.

DHCP is tried first; without a DHCP answer the device assigns itself a
link-local `169.254.0.0/16` address. NTP is enabled with public fallback
servers so TLS works without an RTC battery. The first-boot log is readable at
`/var/log/rumahl-first-boot.log` on the console.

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
- [ ] The console shows the setup URL instead of a Linux login prompt.
- [ ] Browser setup completes in three steps (account, network, device).
- [ ] The setup signs in automatically and the welcome window appears.
- [ ] The log shows account, CA and TPM status.
- [ ] Without a DHCP server, the device gets a `169.254.x.x` address and the
      setup page is reachable on the local link.
- [ ] TPM sealing reports `provisioned at 0x81000001` (if TPM present).
- [ ] `https://<device-ip>/` shows the sign-in page; certificate includes the
      device IP and the configured host names.
- [ ] Admin login succeeds; shell and Settings → This device show the
      addresses.
- [ ] `/recovery` is reachable and the diagnostics render.
- [ ] `rumahl.local` resolves from an mDNS-capable client (or use the IP).
- [ ] Settings → System → Network shows the correct DHCP/static state and can
      change to a fixed address; the connection recovers after the switch.
- [ ] The session lock asks for the password and stores across tabs/reloads.
- [ ] Restart and shut down work from the quick settings (administrator).
- [ ] Reboot: session and device data persist; the clock stays correct.
- [ ] Power loss: device boots again and data persists.
- [ ] Install a signed app from the official store, launch it, and verify its
      data survives a reboot.
- [ ] Optional: system update check reports the correct channel and, when the
      image ships the updater helper, the update can be applied.
- [ ] Optional Wi-Fi: `iwctl station <device> connect <ssid>` or the
      first-boot `FIRST_BOOT_WIFI_*` profile.

## Evidence to record

- Image SHA-256, commit, shell build ID.
- Device model, UEFI firmware version, TPM present/absent.
- Addresses shown on the console and by the check script.
- PASS/FAIL for every checklist item, plus the first-boot log if a step fails.

## Known limitations for this acceptance

- Secure Boot must stay disabled (unsigned boot chain).
- No installer, A/B slots or rollback; the whole disk is flashed and an OS
  update requires reflashing until the A/B updater exists.
- The current development image does not ship `/usr/lib/rumahl/system-update`;
  Settings → System reports system updates as unsupported until it does.
- TPM sealing uses the owner hierarchy without a PCR/measured-boot policy.
- Avahi publishes the fixed name `rumahl.local`; the hostname is stored for the
  UI but does not rewrite the read-only Avahi configuration.
- Wi-Fi is managed by iwd but has not been exercised on physical hardware here.
- There is no default inbound firewall yet; run the device on a trusted network
  until the nftables policy is part of the release.
