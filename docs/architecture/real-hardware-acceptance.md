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
- optionally join a Wi-Fi network in the network step (scan, pick a network,
  enter the passphrase); the same control is in Settings → System → Network;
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
- [ ] `nft list ruleset` shows the `inet rumahl` table and the expected
      `app_ports` elements; `ss -lnt` has no listener reachable from the LAN
      besides 443 and the listed app ports.
- [ ] From another host, `nmap -Pn -p- <device-ip>` (or a port scan) finds only
      443 and the allocated app ports; Docker-published container ports are not
      reachable from the LAN.
- [ ] Settings → System → Network shows the correct DHCP/static state and can
      change to a fixed address; the connection recovers after the switch.
- [ ] The session lock asks for the password and stores across tabs/reloads.
- [ ] Restart and shut down work from the quick settings (administrator).
- [ ] Reboot: session and device data persist; the clock stays correct.
- [ ] Power loss: device boots again and data persists.
- [ ] Install a signed app from the official store, launch it, and verify its
      data survives a reboot.
- [ ] A/B layout: `lsblk -o NAME,PARTLABEL,SIZE` shows `rumahl-root-a`,
      `rumahl-root-b` and a 512 MiB ESP; `/boot` is mounted and
      `/boot/EFI/BOOT/grubenv` is 1024 bytes.
- [ ] `POST /api/v1/shell/system-updates/install` with a locally signed bundle
      writes the inactive slot and reboots into it; the settings page shows the
      new active slot and the new version.
- [ ] Rollback: boot the new slot with `rumahl-boot-ok.service` masked (or
      `boot_ok=0` in grubenv); after the second failed start GRUB boots the
      previous slot again and the data partition is intact.
- [ ] A bundle without a signature, with an unknown key or with a modified
      manifest is rejected and no partition is written.
- [ ] Installer: boot the flashable image from USB, open the setup page, use
      *Install on this device*, choose the internal disk, confirm, and wait for
      "Done". Remove the medium, boot the internal disk and run the setup.
      `sgdisk -p /dev/nvme0n1` shows ESP, root A, root B and the data
      partition; the data partition is labelled `rumahl-data`.
- [ ] The installer refuses the running disk and any disk smaller than 8 GiB.
- [ ] Store trust refresh: the platform log shows
      `store trust: version N (...)`, and
      `/var/lib/rumahl/store-trust/package-trust-store.json` contains the
      published publisher keys.
- [ ] Add a new publisher key to `trust/store-trust.json`, bump `version`, sign
      it offline and publish it. After the refresh the device accepts a package
      signed with the new key **without a new OS image**.
- [ ] Revoke the key the same way; the next install is rejected while existing
      installations keep running.
- [ ] Roll back the published trust document (lower `version`) and confirm the
      device rejects it and keeps the higher stored version.
- [ ] Secure Boot: when the image was built with `RUMAHL_SECURE_BOOT_KEY` and
      `RUMAHL_SECURE_BOOT_CERT`, enroll the certificate in the firmware db and
      boot with Secure Boot enabled; Settings → System → About shows
      *Secure Boot firmware: enabled*. Without signing, the image must stay on
      the disabled setting.
- [ ] Wi-Fi: scan in the setup network step, join a WPA2 network, and confirm
      the device gets a DHCP address; a wrong passphrase is rejected and does
      not leave an autoconnect profile behind.
- [ ] Wi-Fi in Settings → System → Network shows the connected SSID, can
      disconnect and reconnect, and survives a reboot.
- [ ] Optional: a first-boot `FIRST_BOOT_WIFI_*` profile still works.

## Evidence to record

- Image SHA-256, commit, shell build ID.
- Device model, UEFI firmware version, TPM present/absent.
- Addresses shown on the console and by the check script.
- PASS/FAIL for every checklist item, plus the first-boot log if a step fails.

## Known limitations for this acceptance

- Secure Boot must stay disabled unless the image was built with the signing
  key pair; the default image has an unsigned boot chain.
- No installer, A/B slots or rollback; the whole disk is flashed and an OS
  update requires reflashing until the A/B updater exists.
- The current development image does not ship `/usr/lib/rumahl/system-update`;
  Settings → System reports system updates as unsupported until it does.
- TPM sealing uses the owner hierarchy without a PCR/measured-boot policy.
- The installer and the A/B updater are implemented but have not been run on
  physical hardware in this workspace; the checklist above is the acceptance
  gate. The installer does not encrypt the data partition.
- Avahi publishes the fixed name `rumahl.local`; the hostname is stored for the
  UI but does not rewrite the read-only Avahi configuration.
- Wi-Fi is managed by iwd; the browser flow has been exercised against a fake
  broker, not on physical hardware. Only printable-ASCII SSIDs are accepted
  (no `=`, `/` or `\`), because the iwd profile name is the SSID.
- The nftables policy has been reviewed but not applied on physical hardware in
  this workspace (no `CAP_NET_ADMIN`); the acceptance run must confirm it.
- Container apps publish their declared ports on the loopback interface only;
  direct LAN access to a container port is not part of the current policy.
