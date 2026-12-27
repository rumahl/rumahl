# rumahl OS aus diesem ZIP bauen

Dieses ZIP ist ein vollständiger Quellstand inklusive der aktuellen, noch nicht
committeten Änderungen. Es ist **kein Git-Repository** und benötigt keins.
Enthalten sind auch:

- `platform-buildroot/deployment/package-trust-store.json` (öffentlicher
  rumahl-Store-Schlüssel; `build.sh` nutzt die Datei standardmäßig)
- `assets/upstream/` (gepinnte Wallpaper-Assets, damit `pnpm assets` offline
  funktioniert)
- `frontend/pnpm-lock.yaml` und `Cargo.lock`

Nicht enthalten sind bewusst `.rumahl-dev/`, `.git/`, `node_modules/`,
`target/`, Buildroot-Ausgaben, Backups, Core-Dumps und Zugangsdaten.

Das ZIP ist auch mit dem **rumahl source Sync Tool** kompatibel: Das Tool
überschreibt/ergänzt Dateien, löscht aber nie alte Dateien aus früheren
Branch-Ständen. `platform-buildroot/image/build.sh` führt deshalb vor dem Build
automatisch `scripts/clean-sync-source.py` aus. Das Script entfernt nur Dateien,
die nicht im mitgelieferten `scripts/source-sync-manifest.txt` stehen, und
schützt Buildroot-Ausgaben, `node_modules`, `target`, `.rumahl-dev`, generierte
Assets und lokale Sync-Helfer. Manuell (z. B. vor `pnpm --dir frontend build`):

```sh
python3 scripts/clean-sync-source.py --dry-run
python3 scripts/clean-sync-source.py
```

## 1. Entpacken

```sh
unzip rumahl-local-build-2026-12-22-v21.zip -d rumahl-os
cd rumahl-os
```

Pfad ohne Leerzeichen und mit mindestens **20 GiB**, besser 40+ GiB, freiem
Speicher auf dem Build-Host verwenden.

## 2. Build-Host vorbereiten (einmalig)

Empfohlen: Ubuntu/Debian x86_64 mit Internetzugang für Buildroot-, Cargo- und
pnpm-Downloads.

```sh
sudo platform-buildroot/image/host-setup.sh
```

Falls Rust noch fehlt:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

Der Build nutzt Rust aus `rust-toolchain.toml`, Node 22.12+/24 und
pnpm 11.19.0. Der erste Build lädt Buildroot 2026.08.2 (SHA-256 geprüft) herunter
und dauert je nach Maschine etwa 1–3 Stunden. Danach liegt der Cache unter
`buildroot/` und kann für weitere Builds weiterverwendet werden.

## 3. QEMU-Image bauen und testen

Empfohlen für die vollständige Abnahme (baut das QEMU-Image, richtet Testdaten
ein, bootet die VM und führt die HTTPS-Checks aus):

```sh
echo '127.0.0.1 rumahl.home.arpa' | sudo tee -a /etc/hosts
platform-buildroot/image/acceptance.sh
```

Nur bauen (ohne QEMU-Start):

```sh
platform-buildroot/image/build.sh
```

Das QEMU-Image liegt danach unter `buildroot/output/images/`. Starten:

```sh
platform-buildroot/image/boot.sh --output buildroot/output
```

Optional mit Host-ccache für schnellere Wiederholungsbauten:

```sh
platform-buildroot/image/build.sh \
  --config-fragment platform-buildroot/image/ccache.fragment
```

## 4. echtes x86-64-UEFI-Disk-Image bauen

```sh
platform-buildroot/image/build.sh \
  --defconfig rumahl_x86_64_uefi_defconfig \
  --output buildroot/uefi-output \
  --artifacts buildroot/uefi-artifacts \
  --trust-store platform-buildroot/deployment/package-trust-store.json
```

Ergebnis: `buildroot/uefi-output/images/rumahl-disk.img`.

Für eine echte Hardware ohne automatische Erstinstallation **kein**
`--first-boot-env` setzen. Das Gerät bootet dann ohne Konsolen-Login und ohne
interaktiven Konsolen-Assistenten direkt in den Web-Setup-Modus: `https://<Geräteadresse>/`
(und `/login`) leiten auf `/setup` um. Im Browser werden Administratorkonto,
Anzeigename, Gerätename, Passwort und ein getrenntes Wiederherstellungspasswort
(jeweils mindestens 15 Zeichen) festgelegt. Nach dem Absenden wird das Konto
angelegt, `/var/lib/rumahl/recovery-auth.json` geschrieben, `.provisioned`
gesetzt und das Gerät automatisch neu gestartet. Danach erscheint die normale
Anmeldung. Die erreichbaren Geräteadressen werden auf der Konsole und im
Setup-Protokoll ausgegeben; das Bootstrap-Log liegt unter
`/var/log/rumahl-first-boot.log`.

Für QEMU/Test kann eine Kopie von
`platform-buildroot/deployment/first-boot.env.example` als `--first-boot-env`
übergeben werden (nur Entwicklungs-/Testdaten); dann läuft der Erststart
unbeaufsichtigt mit `FIRST_BOOT_PASSWORD`.

## Hinweise zu den aktuellen Änderungen

- **Web-Setup-Modus:** Automatische Weiterleitung unauthentifizierter Browser
  auf `/setup`; die Setup-Seite und alle Meldungen sind auf Deutsch und
  Englisch verfügbar. Der Abschluss ist nur vor der Provisionierung möglich und
  zeigt niemals Passwörter in Logs, URLs oder Fehlermeldungen.
- **First-Boot-Fixes:** `rumahl-first-boot.service` und
  `rumahl-recovery-password.service` schreiben nicht mehr auf das schreibgeschützte
  `/etc`. Der Recovery-Verifier liegt jetzt auf dem persistenten Daten-Volume
  unter `/var/lib/rumahl/recovery-auth.json`; die Passwort-Sperrliste unter
  `/var/lib/rumahl/password-blocklist.txt`.
- **Gerätename:** Der im Web-Setup gewählte Name wird persistent gespeichert,
  beim Start als Kernel-Hostname gesetzt, in mDNS/Avahi, nginx-Host-Allowlist
  und TLS-SANs aufgenommen und vom Platform-Service akzeptiert.
- **Lokale Konsole ohne serielle Konsole:** Der Kernel aktiviert jetzt
  VT/Framebuffer-Konsole sowie PS/2-/USB-Tastatur; GRUB nutzt die lokale
  Anzeige als primäre Konsole (serielle Ausgabe bleibt optional), und
  `getty@tty1` ist fest aktiviert. Damit erscheint der Login auf Monitor und
  Tastatur auch ohne serielles Kabel.
- **Linux-Login mit dem Setup-Benutzer:** Das Web-Setup (und der unbeaufsichtigte
  Dev-Erststart) legt zusätzlich einen SHA-512-crypt-Verifier in
  `/var/lib/rumahl/linux-login.tsv` ab. Der Boot-Dienst
  `rumahl-linux-auth.service` übernimmt den Benutzer idempotent in persistente
  `/var/lib/rumahl/linux-auth/{passwd,shadow,group}`-Dateien auf dem
  Daten-Volume, bindet sie vor `getty` über die schreibgeschützten
  `/etc`-Dateien und setzt den Besitzer von `/user/<name>` auf den neuen
  Linux-Benutzer. Das Klartext-Passwort wird nie gespeichert oder geloggt.
  Benutzeranlage, Passwort-Reset, Profil-/Statusänderungen und Löschungen in der
  Web-Administration aktualisieren denselben Datensatz; beim nächsten Start
  werden neue/geänderte Konten übernommen, deaktivierte Konten gesperrt und
  gelöschte Konten entfernt.
- **Persistente Netzwerk-Konfiguration:** Kabel-Konfiguration wird nicht mehr in
  das schreibgeschützte `/etc/systemd/network` geschrieben, sondern dauerhaft
  unter `/var/lib/rumahl-host/network/10-rumahl-*.network` gespeichert und vom
  Boot-Dienst `rumahl-network-config.service` vor `systemd-networkd` nach
  `/run/systemd/network/` veröffentlicht. Der Host-Broker spiegelt Änderungen
  sofort in den Runtime-Pfad.
- **Gerätezertifikat & Setup-Komfort:** `/device-ca.pem` lädt die öffentliche
  Device-CA herunter (verlinkt in Setup-, Abschluss- und Anmeldeseite). Der
  Setup-Abschluss meldet einen fehlgeschlagenen automatischen Neustart jetzt
  sichtbar und bietet auf der Abschlussseite einen „Jetzt neu starten“-Button
  über `/api/v1/setup/restart`. `/setup` und `/api/v1/setup/complete` sind
  zusätzlich rate-limitiert.
- **Setup-Hinweis auf der Konsole & schneller Start:** `/run/rumahl/issue` wird
  beim Start über `/etc/issue` bind-gemountet; vor der Provisionierung zeigt die
  lokale und serielle Konsole „rumahl OS einrichten“ mit allen HTTPS-Adressen
  und noch keinen Linux-Login-Prompt (`getty@tty1`/`serial-getty@ttyS0` starten
  erst nach `.provisioned`). `systemd.tpm2_wait=0` verhindert den
  90-Sekunden-TPM-Timeout auf Geräten ohne TPM, sodass Web-Setup und Web-Panel
  nach dem Neustart sofort erreichbar sind.
- Settings → System enthält eigene Seiten für Hardware, Netzwerk, Speicher,
  System und Client; die Plattform-Konfiguration ist entfernt.
- Die echte Netzwerk-Konfiguration (Kabel: DHCP/statisch; WLAN: Profile
  hinzufügen/entfernen) läuft über den privilegierten `rumahl-host-config`-
  Broker (`/var/lib/rumahl-host/network/10-rumahl-*.network`, veröffentlicht nach `/run/systemd/network/`, und `/var/lib/iwd/*`).
- Recovery/RRE bleibt unabhängig und benötigt weiterhin das bei der Einrichtung
  erzeugte eigene Recovery-Passwort.
- Die sieben lokalen UEFI-/Host-Fixes (Kernel-Hash, `rumahl-apps`-Gruppe,
  Gateway-Socket, Host-Port-Allowlist, `merge_config.sh`, UEFI-Boot-Skript,
  Docker-Drop-ins) sind im Quellstand enthalten und liegen zusätzlich als
  `rumahl-local-fixes-20261222.zip` bei. Das Sync-TUI wendet das neueste
  `rumahl-local-fixes-*.zip` nach jedem Sync an; die neue Datei ersetzt dabei
  die älteren `rumahl-local-fixes-2026122*.zip`.

- **Weitere Betriebs-Fixes:** Schreibende Web-APIs (Netzwerk, Admin, Dateien,
  Apps, Einstellungen) akzeptieren jetzt `Origin` von allen konfigurierten
  Hosts und Geräte-IPs statt nur von `RUMAHL_PUBLIC_ORIGIN`; damit
  funktionieren Einstellungen auch beim Zugriff über die LAN-IP oder den
  gewählten Gerätenamen. `/var/user` hat Modus `2771` (Durchqueren für
  Linux-Login-Nutzer, Gruppe `rumahl-apps` behält Schreibrechte), und
  Benutzer-Umbenennungen verschieben das Home-Verzeichnis mit.




- **Nachvollziehbare Aktionen statt Blackbox:** Installation, Aktualisierung,
  Deinstallation sowie Start und Stopp von Apps laufen serverseitig als
  protokollierte Operation mit stabiler ID und echten Phasen (`staging`,
  `verifying`, `preparing`, `starting`, `finalizing`, `removing`, `stopping`).
  Der Import-Request antwortet sofort mit `202 Accepted`; Fortschritt und
  Ergebnis kommen über den Shell-WebSocket (`app_operation`) und bleiben über
  `/api/v1/shell/apps/operations[/{id}]` auch nach einem Neuladen abrufbar.
  Die 30-Sekunden-Katalogabfrage und der 2-Sekunden-Snapshot-Poller wurden
  entfernt; erfolgreiche schreibende API-Aktionen senden stattdessen
  `state_changed`, App-Änderungen zusätzlich `app_catalog_changed`. Die
  Oberfläche aktualisiert Katalog, Laufzeitstatus, Einstellungen, Workspace,
  Betriebsmodus und Desktop-Dateien daraufhin sofort ohne Timer.
- **Eindeutige, nützliche Fehlermeldungen:** Fehlgeschlagene Aktionen liefern
  strukturierte Fehlercodes mit sicherem Detail und Retry-Hinweis
  (`action-failed` bzw. `operation.error`). Der Runtime-Supervisor überträgt
  Fehlercode und Ursache über den Control-Kanal (z. B. `image-pull-timeout`,
  `image-pull-failed` inklusive Docker-Fehlermeldung, `app-endpoint-not-ready`,
  `container-start-failed`). Die Oberfläche übersetzt diese Codes auf Deutsch
  und Englisch in konkrete Handlungshinweise und zeigt die technische Ursache
  als Detail statt „konnte nicht installiert werden“.
- **Home Assistant & große Container-Apps:** Der Import-Request läuft nicht
  mehr nach 75 Sekunden in einen nginx-`504`-Timeout (die Oberfläche meldete
  fälschlich einen Fehler, während die Installation im Hintergrund weiterging).
  Nginx-Proxy-, Supervisor-Antwort- und Registry-Pull-Timeouts wurden auf
  1200/1200/900 Sekunden angehoben; die Endpoint-Bereitschaft wartet bis zu
  300 Sekunden. Store-App-Symbole werden nach dem Laden bzw. Installieren
  lokal zwischengespeichert, sodass auch installierte Apps in Launcher,
  Desktop und Einstellungen ihr echtes Logo statt des Anfangsbuchstabens
  zeigen. Für das signierte Home-Assistant-Paket, dessen DHCP-Watcher einen
  Raw-Socket benötigt, gewährt der Runtime-Supervisor gezielt `NET_RAW` im
  isolierten App-Netzwerk (bis das signierte Store-Manifest die Capability
  selbst deklariert).
- **Stabile IP-Adresse (v35 aktualisiert):** Die persistierte machine-id liegt
  zusätzlich im `/etc`-Overlay (`/var/lib/rumahl/linux-auth/etc/machine-id`) und
  wird mit `/var/lib/rumahl-host/machine-id` synchronisiert, bevor das Overlay
  gemountet wird. Kabel- und WLAN-Profile verwenden `SendHostname=no`, die
  physische MAC bleibt unverändert (`MACAddressPolicy=keep`), und DHCPv4 nutzt
  eine einmalig persistierte Client-ID (`/var/lib/rumahl-host/dhcp-client-id`,
  `ClientIdentifier=0x…`) sowie `RequestAddress` aus der zuletzt verwendeten
  IPv4. WLAN wird vollständig von `systemd-networkd` (`20-wireless.network`)
  statt von iwds eigenem DHCP-Client konfiguriert. Die DHCPv6-DUID bleibt per
  `[DHCPv6] DUIDType=link-layer` an die Schnittstelle gebunden. Der Gerätename
  wird bereits vor `systemd-networkd` aus `/var/lib/rumahl/hostname` gesetzt
  und beim Setup-Neustart nicht mehr live im laufenden System geändert.
  Bestehende persistente Auto-Profile unter `/var/lib/rumahl-host/network`
  werden beim Start abschnittsweise ergänzt (ohne Schlüssel in fremde
  Abschnitte zu schreiben).
- **Terminal wie beim lokalen/SSH-Login – für jedes Konto:** Das Image aktiviert
  den nativen Terminal-Host (`RUMAHL_TERMINAL_HOST=1` und
  `RUMAHL_TERMINAL_ACCOUNT_SHELL=1`) und deaktiviert dort den Sandbox-Modus, damit
  das Terminal immer das eigene Linux-Konto verwendet. Der privilegierte
  `rumahl-host-config`-Broker startet den PTY-Helfer
  (`/usr/libexec/rumahl-terminal-host.py`) für das angemeldete Linux-Konto:
  gleicher Benutzer, Home `/user/<name>`, Login-Shell `/bin/sh` und identische
  Rechte wie bei SSH bzw. der lokalen Konsole. Das gilt jetzt für jedes
  Web-Konto (nicht nur Administratoren); der Helfer senkt seine Rechte ebenfalls
  auf das Zielkonto, und die Freigabe bleibt auf Developer-Modus und
  Passwortbestätigung pro Verbindung beschränkt. Neue, umbenannte, gelöschte
  oder passwortgeänderte Konten werden sofort über den Broker in die
  persistenten Linux-Datenbanken und die live bind-gemounteten
  `/etc/passwd`/`shadow`/`group` übernommen – ohne Neustart.
- **Prozessliste wie im Windows-11-Task-Manager:** Die Seite „Prozesse“ im
  Aktivitätsmanager ist eine echte, fokussierte Tabellenansicht: eigene
  Titlebar mit Suche, darunter dauerhaft sichtbare Filter- und Aktionsbuttons,
  darunter die randlose Tabelle, die die ganze rechte Seite ausfüllt (kein
  Kartenrahmen, keine Außenabstände). Nur die Zeilen scrollen, Tabellenkopf
  bleibt oben stehen. Aktive Filter (Alle, Aktiv, Dienste, Kern, Angehalten,
  Meine) nutzen die RUI-Auswahlgruppe (`RumahlButtonGroup`) in der Toolbar
  direkt unter der Titlebar und filtern zusammen mit der Suche sofort; Klick
  wählt eine Zeile, Strg/⌘-Klick
  mehrere, Shift-Klick einen Bereich. Die Aktionsleiste bietet „Task beenden“,
  „Sofort beenden“, „Anhalten“ und „Fortsetzen“. Die Aktionen laufen über
  `/api/v1/shell/processes/action` und den privilegierten Host-Broker; normale
  Konten dürfen eigene Prozesse steuern, Administratoren weitere Prozesse.
  Geschützte Kernprozesse (Platform-Service, Display-Service, App-Supervisor,
  Host-Service, Recovery usw.) werden auch im Prozess-Backend abgewiesen und
  können nur durch vollständigen OS-Neustart/Shutdown beendet werden. Alle
  Systemdienste und Daemons erscheinen als echte Prozesse mit freundlichen
  Namen (z. B. „Platform Service“, „Display Service“, „App Supervisor“,
  „rumahl Update Service“); „rumahl Linux Runtime (RLR)“ bleibt als RLR-Kürzel
  sichtbar.
- **Activitys (ehemals Activity Log) überarbeitet:** Die App heißt jetzt
  durchgängig „Activitys“. Suche, RUI-Stufenfilter (`RumahlButtonGroup`),
  Filter, Aktualisieren und Export sitzen in der eigenen Titlebar; darunter
  beginnt sofort die randlose Tabelle, die die komplette restliche Fläche
  ausfüllt und deren Kopf stehen bleibt. Die Ereignisdetails erscheinen als
  Seitenbereich statt unter der Tabelle; weitere Filter (Aktion, Akteur, Ziel)
  bleiben einklappbar. Auf Mobilgeräten bleibt die Kartenansicht mit Suche in
  der kompakten Leiste erhalten.
- **Aktivitätsdiagramm als Glas-Ausschnitt mit Flüssigkeit dahinter:** Die
  Diagramme in der Aktivitätsanzeige und in den Ressourcenkarten sind jetzt wie
  ein Ausschnitt in einer Glasfläche aufgebaut: außen eine RUI-Glasfassung
  (`--control-fill`, `--control-recess`, `--control-filter`) und darunter in
  einem eigenen dunklen Behälter die Flüssigkeit. Um den Ausschnitt herum
  schimmert nur das farbige Licht der Flüssigkeit (zurückhaltender,
  unregelmäßig pulsierender Lichtsaum, kein Schleier über der Flüssigkeit). Im
  dunklen Tank wirkt die Flüssigkeit wie eine echte, leicht durchscheinende
  Flüssigkeit: weicher Farbverlauf mit Tiefe, dezenter Halo/Glow ohne Neon-Effekt,
  Kontaktschatten, feiner Meniskus, langsame Caustic-Lichtflecken und
  unregelmäßig aufsteigende Bläschen. Die Oberfläche atmet zusätzlich mit einer
  langsamen, organischen Welle; neue Messwerte werden über eine
  rAF-Interpolation weich eingeblendet (inklusive Achsenmaximum), sodass der
  Spiegel flüssig gleitet statt zu springen. Die Glasfassung nutzt die
  RUI-Materialien und ist für Glass-, Transparenz-pur- und Solid-Modus
  abgestimmt: Die Glasfassung nutzt direkt `--control-recess`/`--control-fill`,
  im Glass- und Transparenz-pur-Modus ist auch der Innenraum transparent. Im
  Light Mode bleiben Fassung, Tank und Flüssigkeit durchgehend hell mit weichen
  hellen Schatten statt dunkler Flächen. Die Flüssigkeit wurde im Glass-Modus
  (hell und dunkel) im echten Dev-Server getestet und verfeinert: sanftere
  Wellen, seitliche Tiefenschärfe, Lichtreflex unter der Oberfläche,
  Caustic-Flecken und feine Bläschenringe mit Hover-Tooltip. Der Kartencontainer um das große Diagramm samt Überschrift/
  Statistik ist entfernt; die Prozentachse steht vertikal links mit dem
  Maximalwert (100 % bei CPU/Speicher) ganz oben und 0 % ganz unten. Die
  natürliche Welle ist an den Rändern gedämpft, sodass der neueste Messwert am
  rechten Rand exakt zur angezeigten Prozentzahl passt. Die rAF-Animationsschleife
  wird bei StrictMode-/HMR-Remounts sauber neu gestartet, sodass das Diagramm
  nach dem ersten Render nicht mehr auf alten Messwerten stehen bleibt. Beim
  Hovern erscheint ein Tooltip
  mit dem exakten Wert am Mauszeiger samt Markierungslinie und Leuchtpunkt;
  Vorschau-Miniaturen bleiben ohne Tooltip. Reduzierte Bewegung bzw.
  deaktivierte Animationen werden respektiert.
- **Pro-Kern-, Netzwerk- und Datenträger-Anzeige:** Der Sensors-Endpunkt
  liefert jetzt echte CPU-Auslastung aus `/proc/stat` samt Werten pro Kern,
  Netzwerkdurchsatz aus `/proc/net/dev` sowie Datenträger-Durchsatz und
  Aktivität aus `/proc/diskstats`. Der Aktivitätsmanager zeigt Netzwerk und
  Datenträger als eigene Metriken mit Verlauf und aktuellen Empfangs-/Sende-
  bzw. Lese-/Schreibraten; bei CPU erscheint ein Windows-artiges Pro-Kern-Raster
  mit Mini-Diagrammen. Die Sensorwerte werden jede Sekunde in einem rollenden
  60-Sekunden-Fenster erfasst: Neue Werte laufen rechts hinein, ältere wandern
  nach links und verschwinden dort wie im Windows-Task-Manager; dadurch haben
  die Diagramme mehr Positionen und bleiben gleichzeitig aktuell. Die
  Vorschaufarben von Netzwerk und Datenträger passen jetzt exakt zur jeweiligen
  Diagrammfarbe. Hover-Markierung und
  aufsteigende Bläschen werden per ResizeObserver seitenverhältnis-kompensiert,
  sodass sie rund statt gequetscht dargestellt werden.
- **Überarbeitete Übersicht & sortierbare Prozessliste:** Die Übersicht ist
  jetzt ein kompaktes Dashboard mit Schnellzugriff auf Auslastung und
  Aktivitätsprotokoll; die Ressourcenkarten zeigen CPU, Speicher, Temperatur,
  Netzwerk, Datenträger und Uptime. In der Prozessliste lassen sich CPU,
  Arbeitsspeicher, Threads und Netzwerk per Klick auf die Spaltenköpfe
  aufsteigend/absteigend sortieren. Prozesse zeigen passende Kategorie-Icons
  (Dienste, Terminal, Browser, Netzwerk, Container, Datenträger usw.), die
  Netzwerkspalte nutzt per-Prozess-Socketzähler aus `ss`; die redundante
  „1 selected“-Anzeige ist entfernt.
- **Seitenleiste einklappbar & einheitliche Tabellenseiten:** Der
  Aktivitätsmanager nutzt jetzt dasselbe verbundene Store-Layout: Titlebar und
  Sidebar teilen eine durchgehende Fläche, der Inhaltsbereich startet mit einer
  24-px-Rundung oben links und eigener Hairline. Das Hamburger-Menü in der
  Titlebar klappt die Sidebar auf eine reine Icon-Leiste (66 px) ein und bleibt
  gespeichert. Die Seiten „Programme“ und „Background services“ nutzen dasselbe
  randlose Tabellenlayout wie „Prozesse“ (inklusive Zähl-Toolbar, ohne
  zusätzliche Karten/Überschriften). Die Diagramme schieben sich als echte
  rollierende Fenster kontinuierlich nach links, neue Werte wandern rechts
  hinein und alte verschwinden – mit Animations-Warteschlange ohne Sprünge oder
  Neuaufbau.
- **Echte App-Icons für Open-Links & Activitys-Icon:** Activitys hat jetzt ein
  eigenes App-Icon (`activity-icon.svg`) im rumahl-App-Iconstil. Alle
  Open-Links/Buttons auf Apps (Activitys, Activity Manager, Settings, Files,
  Store, App-Einstellungen, Taskbar- und Settings-Navigation) verwenden jetzt
  das echte App-Icon statt generischer Symbole.
- **Responsive Titlebars mit Auslagerung nach unten:** Activitys, Activity
  Manager, Files und Store messen ihre Titlebar live und verlegen bei Platzmangel
  gezielt Elemente in eine Toolbar-Zeile unter der Titlebar: Activitys verschiebt
  Filter/Aktionen und bei sehr schmalen Fenstern die Suche, Activity Manager die
  Suche in die Tabellen-Toolbar, Files Aktionen/Suche/Ansichtsschalter in eine
  zweite Toolbar (Navigation und Pfad bleiben oben) und Store die Suche in die
  Inline-Toolbar. Im Store nutzt der „Öffnen“-Button außerdem das echte
  App-Icon, und der „Quellen verwalten“-Link das echte Settings-Icon.
- **Dünner Input-Fokus:** Eingabefelder, Textareas, Selects und Input-Groups
  nutzen jetzt einen einzelnen dezenten 1-px-Fokusrand mit leichtem Accent-Tint
  statt der bisherigen 2-px-Outline samt 4-px-Halo; Settings, Files und Store
  sind angeglichen. Bei zusammengesetzten Input-Groups liegt der Fokusrand nur
  außen – das innere Eingabefeld bleibt ohne zweiten Rahmen.
- **Store-Logo überall als echtes App-Icon:** Store-Titlebar, Leerzustände,
  Store-Quellen in den Einstellungen und der Store-Hinweis in „Store sources“
  verwenden jetzt das echte blaue Store-App-Icon statt des generischen
  Einkaufstaschen-Symbols auf grünem Verlauf. Das Logo bleibt auch bei
  schmaler Titlebar sichtbar.
- **Home Assistant & dynamische App-Ports:** Container-Apps auf einem
  Geräte-Host (IP oder Hostname) bekommen beim ersten Start einen dynamischen
  Port. Die CSP des Shell-Dokuments erlaubt jetzt für die bekannten
  Geräte-Hosts jeden Port (`https://<host>:*`) statt nur die zum Zeitpunkt des
  Seitenladens bereits vergebenen Ports. Dadurch wird ein frisch installiertes
  App-Fenster (z. B. Home Assistant) nicht mehr durch eine veraltete
  `frame-src`/`connect-src`-Regel blockiert. Der Home-Assistant-Container selbst
  startet mit dem offiziellen Image in ca. 6 s und antwortet mit HTTP 302 auf
  `/onboarding.html`; die s6-Overlay-Zeilen sind nur der Container-Start, die
  neue Home-Assistant-Version loggt im Normalbetrieb erst Warnungen/Fehler.
- **Boot-Fixes & Vollbild-Setup-Screen:** Das persistente `/etc`-Overlay behält
  jetzt die traversierbare Rechte 0755; zuvor blockierte der 0700-Modus D-Bus,
  Avahi, den Node-Shell-Renderer sowie networkd/resolved (Permission denied).
  Die persistente Machine-ID übernimmt die systemd-Transient-ID und
  `systemd-machine-id-commit.service` ist maskiert, sodass der Read-only-Root
  keine Fehlermeldung mehr erzeugt. Auf unprovisionierten Geräten übernimmt ein
  eigener Vollbild-Setup-Screen `/dev/tty1` (und optional `/dev/ttyS0`): oben
  ein ASCII-rumahl-Logo, darunter die Einrichtungsanweisung nur auf Englisch
  sowie alle aktuellen globalen IPv4-/IPv6-Adressen als
  `https://…`-Links (ohne interne Docker-/Container-Brücken). Der Screen
  aktualisiert sich live bei neuen DHCP-Adressen und bleibt bis zur Einrichtung
  stehen; die alten scrollenden Banner werden während des Setups nicht mehr
  ausgegeben.
- **Klare Namen für interne Dienste & geschützter OS-Kern:** Interne
  Dienst- und Programmnamen tragen im UI/Prozessmanager kein „rumahl“/„rumahl OS“-
  Präfix mehr (z. B. „Shell“, „Display Engine“, „Glass Engine“, „Display Service“,
  „Platform Service“, „App Supervisor“). Ausnahmen sind die ausdrücklich
  getrennten Komponenten **rumahl Linux Runtime (RLR)** und **rumahl Update
  Service**. Zusätzliche Überwachungs-/Diagnosekomponenten werden getrennt
  ausgewiesen: „System Monitor“, „Diagnostics“ und „Account Sync“. Der OS-Kern
  (`shell`, `platform`, `renderer`, `audit`, `apps`, `monitor`, `diagnostics`,
  `accounts`) kann weder einzeln gestoppt, deaktiviert noch neu gestartet
  werden: `/api/v1/recovery/host` und der Root-Broker lehnen Kern-Neustarts mit
  `403 core-service-protected` ab, und die Recovery-Oberfläche bietet nur noch
  Neustarts für Container-Laufzeit und Netzwerkdienste an. Ein Neustart des
  Kerns erfolgt ausschließlich durch vollständiges Neustarten oder Herunterfahren
  von rumahl OS.
- **rumahl OS ist das OS, Linux ist die Basis (kein apt):** Die eigene
  Ordnerstruktur (`/user`, `/apps`, `/system`), eigene Shell (`rsh`) und eigene
  CLI sind bewusst nicht Debian-kompatibel; Paketverwaltung ist der rumahl
  Store statt apt. `rumahl`/`rml`/`rsh` werden jetzt global unter `/usr/bin`
  installiert (auch für SSH- und lokale Konsolen-Logins). Neue Befehle:
  - `rml install APP` lädt und installiert eine App aus dem rumahl Store
    (App-ID, Slug oder Titel; mit Fortschrittsausgabe), optional `--source URL`
    oder `--file PFAD` für lokale Paketordner/ZIPs.
  - `rml list`, `rml search QUERY`, `rml remove APP`, `rml start APP`,
    `rml stop APP`, `rml update [APP]`.
  Die Befehle sprechen über einen lokalen Unix-Socket (`/run/rumahl-cli/control.sock`)
  mit dem Platform-Service; die Authentifizierung nutzt `SO_PEERCRED` und
  ordnet die Linux-UID dem aktiven rumahl-OS-Konto zu. Installationen laufen
  über denselben AppAccess-/AppOperationManager-Pfad wie der Store und werden
  im Aktivitätsprotokoll sowie im Aktivitätsmanager sichtbar.
- **Linux & rumahl OS: ein gemeinsames Konto-Universum:** `/etc` wird über
  ein persistentes Overlay auf der Datenpartition eingebunden, sodass Linux-
  Werkzeuge wie `passwd` Passwortänderungen atomar schreiben können. Der
  Root-Broker exportiert den Live-Zustand aus `/etc/passwd` und `/etc/shadow`;
  der Platform-Service gleicht ihn alle zwei Sekunden bidirektional ab:
  Passwort-, Anzeigenamen- und Sperrstatus-Änderungen aus Linux landen sofort
  in der rumahl-OS-Kontodatenbank und `linux-login.tsv`. Damit gilt ein in
  Linux geändertes Passwort sofort auch für Web-Anmeldung, Terminal und
  Bestätigungen; ein neues Linux-Konto wird als rumahl-OS-Konto übernommen.
  Umgekehrt bleiben Anlegen, Umbenennen, Deaktivieren, Löschen und
  Passwort-Reset in rumahl OS sofort in Linux wirksam. Der Web-Login versteht
  dafür neben Argon2id auch SHA-512-crypt-Verifier aus `/etc/shadow`
  (verifiziert über OpenSSL); Änderungen werden im Aktivitätsprotokoll als
  `linux-account-sync` festgehalten.
- **Aktivitätsmanager zeigt alle echten Prozesse:** Neuer Endpoint
  `/api/v1/shell/processes` liest `/proc` und liefert jeden Prozess mit PID,
  Name/Befehl, Benutzer, Zustand, Threads, aktuellem CPU-Anteil (aus
  Tick-Deltas) und residentem Speicher. Der Aktivitätsmanager hat eine eigene
  Seite „Prozesse“ mit Suche und Live-Aktualisierung alle drei Sekunden sowie
  eine Prozessanzahl in der Übersicht.
- **Benutzerordner & `/user`-Sichtbarkeit:** `/user` hat jetzt Modus `2775`
  (Gruppe `rumahl-apps` schreibbar für den Platform-Service, für lokale
  Benutzer les- und durchquerbar), sodass `ls /user` die vorhandenen Konten und
  `shared` zeigt. Die privaten Homes bleiben per ACL auf Eigentümer und
  Platform-Service beschränkt. Der Desktop-Ordner heißt überall einheitlich
  `Desktop` (Backend, Dateien-App, Desktop-Fläche, Demo); bestehende
  `desktop`-Ordner werden beim Start automatisch nach `Desktop` verschoben bzw.
  zusammengeführt, und `/user/<name>/desktop` bleibt als Eingabe-Alias gültig.
- **Home Assistant hinter dem App-Proxy:** Der Container-Proxy sendet kein
  `X-Forwarded-For` mehr an Apps. Dadurch lehnt Home Assistant Anfragen vom
  internen Docker-Gateway nicht mehr mit „A request from a reverse proxy was
  received ... but your HTTP integration is not set-up for reverse proxies“
  (HTTP 400) ab; die App funktioniert ohne manuelle `trusted_proxies`-Anpassung.
- **iOS-artige App-Installation:** Während einer Installation oder
  Aktualisierung erscheint das App-Symbol sofort auf Desktop, Launcher und im
  Startmenü. Das Icon zeigt einen Fortschrittskreis mit Prozentanzeige, der
  entlang der echten Betriebsphasen (`staging`, `verifying`, `preparing`,
  `starting`, `finalizing`) wandert. Nach Abschluss verschwindet der Platzhalter
  automatisch und die installierte App erscheint mit gecachtem Store-Logo.
- **Container-Apps & Home Assistant zuverlässig:** Der Nginx-Fehler
  `server_names_hash_bucket_size` beim Reload langer App-Hostnamen wurde behoben;
  dadurch werden dynamisch angelegte App-Ports tatsächlich erreichbar und der
  bisherige Selbstheilungs-Restart-Loop (Watchdog meldete `unresponsive`,
  Server startete den Container neu) entfällt. Runtime-Namespaces und
  ausgelieferte Secrets liegen jetzt persistent unter
  `/var/lib/rumahl-runtime-images/runtime`, sodass Always-on-Apps nach einem
  Reboot automatisch starten und Start/Stopp/Neustart auch nach einem Neustart
  zuverlässig funktionieren. Docker-Fehlerdetails (z. B. fehlende Bind-Quellen)
  werden bis in die UI weitergegeben. Der Watchdog meldet langsame Starts nur
  noch als `launch-failed` und löst keinen Container-Restart mehr aus.
- **Systemordner in Dateien:** `/system` ist jetzt mit Modus `0755` lesbar für
  den Platform-Service; der geschützte Unterordner `/system/root` bleibt `0700`
  und wird in der Dateien-App nicht gelistet.
- **App-Store-Installation:** Öffentliche Store- und Paket-Hosts werden über
  `/etc/resolv.conf` und ohne erzwungenes DNS-over-TLS/DNSSEC aufgelöst
  (`nsswitch.conf` mit `files myhostname dns`, `resolved.conf.d/10-rumahl.conf`).
  Der App-Channel liegt jetzt in einem eigenen Runtime-Verzeichnis
  `/run/rumahl-channel` (Gruppe `rumahl-runtime-control`), das der
  Runtime-Supervisor lesen und in Container mounten kann, ohne Zugriff auf das
  Gateway-Socket-Verzeichnis zu erhalten. Der Kernel aktiviert zusätzlich
  `CONFIG_CGROUPS`, `CONFIG_BPF_SYSCALL`, `CONFIG_BPF_JIT` und
  `CONFIG_CGROUP_BPF`, damit `runc` Container unter cgroup v2 starten kann.
  Fehler beim Installieren werden auch in der App-Detailansicht und der
  Entwickleransicht sichtbar angezeigt (nicht mehr nur auf der Katalogseite).
  Die Store-Installation einer Container-App (`service.redis`) inklusive
  Image-Pull, Container-Start und Runtime-Status wurde in QEMU verifiziert.
- **Build-Fix:** `build.sh` entfernt vor inkrementellen Builds ein eventuell
  vorhandenes `/etc/issue`-Symlink, damit Buildroots `target-finalize` die Datei
  zuverlässig schreiben kann; das Laufzeit-Banner wird per Bind-Mount über
  `/etc/issue` gelegt.

- **Echter globaler Fortschritt & Live-Status:** App-Aktionen senden jetzt einen
  numerischen Backend-Fortschritt `progress` plus Statusdetail statt fester
  Stufen-Sprünge. Registry-Images liefern echte Layer-Fortschritte aus der
  Docker-Ausgabe, Start/Stopp/Neustart und Endpoint-Bereitschaft melden
  laufend Zeit und konkrete Probeursachen. Ein zentraler Status-Monitor im
  Gateway beobachtet alle installierten Apps (Web, Container, Native, Upstream)
  und sendet `app_status_changed`; Desktop, Launcher, Aktivitätsmanager und
  Einstellungen nutzen diesen OS-Stand statt lokaler Annahmen oder eigener
  Abfragen. Das Aktivitätsprotokoll erhält Start-, Erfolgs- und Fehlerereignisse
  aller App-Aktionen; laufende Aktionen mit Prozent und Detail stehen im
  Aktivitätsmanager.
- **Home Assistant & parallele App-Aktionen:** Der Runtime-Supervisor bedient
  Control- und Image-Anfragen jetzt mit einem Worker-Pool, sodass ein langer
  Image-Pull oder Endpoint-Wait eine andere App nicht mehr blockiert. Die
  Browser-Selbstheilung stoppt keine laufenden Container mehr wegen reiner
  „unresponsive“-Meldungen (Ursache der HA-Neustart-Schleife); nur bestätigte
  Crashes und explizite Reparaturen starten einen Container neu. Hängende
  Endpoint-Waits nennen den letzten Probe-Fehler statt nur „80 %“.
- **Benutzerordner, Rechte & Systemansicht:** Benutzer-Heimatverzeichnisse
  werden beim Setup und Start zuverlässig mit `desktop`, `Documents`,
  `Downloads`, `Music`, `Pictures`, `Shared`, `Templates` und `Videos`
  angelegt. POSIX-ACLs (Paket `acl`) geben dem Linux-Login-Benutzer und dem
  Platform-Service gemeinsam Zugriff, ohne andere Konten hineinzulassen;
  `/user/shared` ist für alle lokalen Konten gemeinsam nutzbar. Files → System
  zeigt jetzt schreibgeschützte Ansichten von `/etc` und `/usr`, während
  `/system/root` verborgen bleibt.
- **20-GB-Datenvolume, Auto-Grow & Speicherprüfung:** Das UEFI-Image enthält
  eine 20-GiB-`rumahl-data`-Partition. `rumahl-grow-data.service` erweitert
  beim Boot vor dem Mounten automatisch die letzte Datenpartition und das
  ext4-Dateisystem, wenn die Hardware mehr Platz bietet. Die Speicheranzeige
  bewertet das echte Datenvolume unter `/var`; ein globaler Hinweis warnt vor
  vollem Speicher. App-Installationen, App-Updates sowie System-Update-Download
  und -Installation prüfen vorher den freien Platz und lehnen mit klarer
  Meldung (`storage-full`) ab, wenn der benötigte Platz inklusive Reserve
  fehlt.

## Stand v26 – zusätzliche Betriebs- und UI-Fixes

- **Hermes & Immich lauffähig im Container:** Alle App-Container erhalten jetzt
  die sicheren Basis-Capabilities (`CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `SETUID`,
  `SETGID`, `KILL`) zusätzlich zu `--cap-drop ALL` und
  `no-new-privileges`. Volume-Verzeichnisse für Root-Images starten mit `0755`
  statt `0777` (bestehende `0777`-Altlasten werden beim Start entschärft),
  Platform-User-Volumes bekommen die passenden UIDs. Für das signierte
  Hermes-Paket startet die OS-Kompatibilitätsschicht das Dashboard und legt
  einen deterministischen Installations-Token an, den nur der authentifizierte
  Nginx-App-Proxy als `X-Hermes-Session-Token` setzt. Der Token überlebt
  Service-Neustarts über die persistierte Host-Config. Immichs drei Services
  (App, PostgreSQL, Valkey) starten mit denselben Rechten und werden nicht mehr
  an fehlenden Capabilities oder `0777`-Datenverzeichnissen scheitern.
- **Installations-UI & Installationsprotokoll:** Store, Desktop, Launcher und
  App-Start zeigen das echte App-Logo mit einem kreisförmigen Fortschritt und
  Statuslabels (`Waiting…`, `Installing…`, `Updating…`, `Loading…`). Beim
  Start einer installierten App wird das gecachte Store-Logo an die
  Ladeanzeige weitergegeben. Der Store hat einen eigenen Bereich
  **Installationsprotokoll**, der die serverseitige Operationshistorie inklusive
  aller gemeldeten Phasen, Prozentwerte und Details anzeigt. Rohe technische
  Fehler wie `Connection refused (os error 111)` bleiben aus der dominanten
  Fortschritts-/Fehlermeldung heraus und stehen nur im Protokolldetail; die
  Bereitschaftsprüfung meldet verständliche Statusphasen.
- **Dateien & Benutzer-Homes:** Fehlende Standardordner (`Desktop`, `Documents`,
  `Downloads`, `Music`, `Pictures`, `Shared`, `Templates`, `Videos`) werden
  nicht nur beim Boot, sondern auch beim Zugriff auf ein Home nachgeheilt.
  Dadurch funktionieren `/`, `/user/`, `/user/<name>`, `/user/<name>/Desktop`,
  `/user/<name>/Downloads` und `.`-Pfade auch auf Geräten, auf denen ein Home
  zuvor unvollständig angelegt wurde; `Desktop` zeigt weiterhin die
  App-Verknüpfungen, die Standardordner öffnen die echte Home-Ansicht.
- **Speicherwarnungen entlastet:** Die Schwellen liegen jetzt bei 90 %
  (Warnung) und 95 % (kritisch). Der globale Toast erscheint nur noch im
  kritischen Bereich, einmal pro Stufe, mit automatischem Ausblenden und
  merkt sich die Stufe bis sich der Speicher wieder erholt. Im normalen
  Warnbereich zeigen stattdessen ein Ausrufezeichen in Einstellungen → Speicher
  (Navigation und Übersicht), das Speicher-Banner in der Übersicht des
  Aktivitätsmanagers sowie eine direkte Warnung am betroffenen Datenträger/Volume
  die Lage an. Die Speichermetrik zählt damit auch in `sensors`/`read_disks`.


## Stand v27 – Energie, Laufzeit-Speicher und Icon-Konsistenz

- **Neu starten & Herunterfahren:** Einstellungen → System bietet für
  Administratoren jetzt „Neu starten“ und „Herunterfahren“ mit einem
  Warnungsmodal (offene Apps/Dienste und ungespeicherte Änderungen gehen
  verloren). Der Platform-Service beauftragt den privilegierten Host-Broker,
  der zuerst das Lifecycle-Intent (`restarting`/`shutting-down`) schreibt und
  dann `systemctl reboot --no-block` bzw. `systemctl poweroff --no-block`
  ausführt. Damit erhalten verbundene Browser weiterhin ein sauberes
  Lifecycle-Ereignis und die richtige Neustart-/Power-Off-Ansicht; die Aktion
  wird im Audit-Protokoll festgehalten.
- **Laufende Speichervergrößerung:** `rumahl-grow-data.timer` +
  `rumahl-grow-data-online.service` prüfen alle fünf Sekunden, ob die
  zugrunde liegende Festplatte vergrößert wurde, erweitern die letzte
  `rumahl-data`-Partition live und vergrößern das gemountete ext4-Dateisystem
  mit `resize2fs` (ohne unmounted-only `e2fsck`). Ohne Änderung ist der Check
  ein günstiger No-op. Die Speicherseite aktualisiert sich alle fünf Sekunden
  sowie beim Fokus-/Sichtbarkeitswechsel, sodass neue Kapazitäten automatisch
  erkannt werden.
- **Konsistente Icons in Dateien und Apps:** In Dateien zeigen App-Verzeichnisse
  unter `/apps` wieder normales Ordner-Artwork statt überall App-Logos; auf dem
  Desktop bleiben App-Verkürzungen mit ihrem echten Icon. Aktionen ohne
  Icons in der Nachbarschaft (u. a. „Öffnen“ im Store, „Dateien öffnen“ unter
  Speicher, „Store öffnen“ in den Store-Quellen, „Alle Activitys“ in der
  Übersicht) sind jetzt ebenfalls icon-frei; Navigationsleisten verwenden
  durchgehend ihre normalen UI-Icons statt eingestreuter App-Logos.


## Stand v28 – zuverlässige Container-Installation & Installations-Ansichten

- **Open-WebUI-/Docker-Timeout behoben:** Die Endpoint-Bereitschaft fragte
  bisher alle 100 ms den Container per `docker inspect` ab und flutete den
  Docker-Daemon; unter Last (Hermes + Home Assistant + Installation) liefen
  Docker-Befehle dann in den 15-Sekunden-Timeout (`container lookup`). Jetzt
  wird die Container-IP nur einmal gelesen und danach nur noch der HTTP-Port
  geprüft (500-ms-Intervall), der Docker-Befehlstimeout liegt bei 60 s,
  schreibgeschützte Docker-Lookups werden bei Timeout einmal wiederholt, die
  Endpoint-Abfrage scannt den Stack-Zustand nicht mehr doppelt und
  `publish_endpoint` versucht die Endpoint-Auflösung bis zu dreimal, bevor der
  Installationsvorgang fehlschlägt. Der App-Statusmonitor prüft im
  5-Sekunden-Intervall.
- **Desktop-Installationsicon:** Das App-Icon auf dem Desktop (und im
  Launcher) wird während der Installation sichtbar abgedunkelt/entsättigt und
  erhält einen kräftigeren Fortschrittskreis mit Akzentfarbe; Statuslabel
  bleibt darunter.
- **Store → Meine Apps → Installing Apps:** Oben in der App-Bibliothek
  erscheint während einer Installation/Aktualisierung der Bereich
  **Installing Apps** mit echtem App-Logo, Kreis-Fortschritt, Prozentwert,
  aktuellem Status und Detailtext. Auch wenn sonst keine installierte App
  vorhanden ist, bleibt der Bereich sichtbar.
- **Dateien-Skeleton:** Die Explorer-Abfrage hängt nicht mehr von der
  Objektidentität der Desktop-App-Liste ab; Installationsfortschritt oder
  Statusereignisse starten die Dateiliste nicht mehr neu und lassen den
  Skelett-Zustand nicht mehr hängen. Ein stabiler Desktop-Schlüssel löst nur
  noch bei echten App-/Ordneränderungen ein Neuladen aus.



## Stand v29 – stabile Netzwerkidentität, App-Icons, Energie-Feedback & Home-ACL

- **Stabile IP-Adresse über Neustarts:** Die Netzwerkkonfiguration bindet die
  persistente Machine-ID zusätzlich über `/run/machine-id`, veröffentlicht auch
  für die mitgelieferten `/etc/systemd/network`-Fallbackprofile gepatchte
  Laufzeitkopien mit `ClientIdentifier=mac`, `DUIDType=link-layer`,
  `SendHostname=no`, `IPv6PrivacyExtensions=false` und
  `IPv6LinkLocalAddressGenerationMode=eui64`. Eine explizite
  `.link`-Datei hält die Hardware-MAC stabil. Die zuletzt erhaltene IPv4-Adresse
  wird auf der Datenpartition gespeichert und beim nächsten Start als
  `RequestAddress` angefragt. Der Gerätename wird vor `systemd-networkd`
  gesetzt und später nur noch geändert, wenn er tatsächlich abweicht.
- **App-Icons überleben Neustart und neuen Browser-Ursprung:** Der Server
  persistiert Store-Icon-URLs in `/var/lib/rumahl/app-icons.json` über
  `GET/PUT /api/v1/shell/app-icons`. Der Browser synchronisiert seinen Cache
  bidirektional und der Shell-Start füllt fehlende Icons bereits installierter
  Apps einmalig aus dem offiziellen Store-Index, auch wenn der Store nicht
  geöffnet wurde.
- **Sofortige Reaktion bei Neustart/Herunterfahren:** Einstellungen → System
  zeigt unmittelbar nach der Bestätigung einen bildschirmfüllenden
  Statusbildschirm mit Spinner und Text; der Platform-Service sendet das
  `system_lifecycle`-Ereignis schon beim Akzeptieren des Power-Auftrags, bevor
  systemd die Dienste beendet. Auch die Setup-Abschlussseite zeigt sofort einen
  Spinner und wechselt sichtbar von „Neustart wird ausgelöst“ über „Gerät wird
  neu gestartet“ zu „Anmeldung wird geöffnet“.
- **Installationskreise & Store-Details:** Desktop und Launcher zeigen den
  Installationskreis jetzt mittig auf dem abgedunkelten App-Icon als weißen
  Ring (iOS-Stil). In den Store-Details entfällt das Installationspanel unter
  dem Header; stattdessen ist das App-Icon links etwas kleiner und trägt bei
  Installation/Aktualisierung den zentrierten Kreis. Installationsdetails
  bleiben unter „Meine Apps → Installing Apps“ sichtbar.
- **Dateien: `/user/<name>/Music` & Co. wieder erreichbar:** Ursache war eine
  fehlende Kernel-Option: `CONFIG_EXT4_FS_POSIX_ACL` war nicht gesetzt, daher
  konnten die beim Boot gesetzten POSIX-ACLs nicht auf dem ext4-Datenvolume
  wirken und der Platform-Service verlor nach dem Chown an den Linux-Benutzer
  den Zugriff auf dessen Home. Die Option ist jetzt in beiden Kernel-Konfigs
  explizit aktiviert (`CONFIG_EXT4_FS_POSIX_ACL=y`, `CONFIG_FS_POSIX_ACL=y`);
  ACL-Fehler werden geloggt, und neu aus Linux importierte Konten lösen sofort
  den Root-Helfer zur Rechte-/ACL-Reparatur aus.
- **Immich & App-Datenlimit:** Das bisherige Standardlimit von 256 MiB pro App
  war für echte Container-Apps viel zu klein und wurde fälschlich als
  „Speicher voll“ angezeigt. Das Standardbudget liegt jetzt bei 16 GiB
  (administrativ bis 1 TiB einstellbar), die Messgrenzen wurden erhöht und
  Messfehler werden nicht mehr als Limitüberschreitung gemeldet. Eine eigene
  übersetzte Meldung erklärt das App-Datenlimit und verweist auf die
  Speichereinstellungen. Die Laufzeit-Speichervergrößerung unterstützt
  zusätzlich NVMe-Rescans und einen `blockdev --rereadpt`-Fallback.


## Stand v30 – cgroup v2 RAM-Regelung pro App & ZRAM

- **cgroup v2 vollständig aktiviert:** Die Kernel-Konfiguration aktiviert
  zusätzlich `CONFIG_CGROUP_SCHED`, `CONFIG_FAIR_GROUP_SCHED`, `CONFIG_SWAP`,
  `CONFIG_ZRAM` und den LZ4-Backend-Compressor. Systemd betreibt die
  einheitliche cgroup-v2-Hierarchie; Container-Apps laufen mit echten
  `memory.max`-Limits über Docker/runc.
- **Dynamisches RAM-Limit pro App:** Container-Apps erhalten ein persistentes
  App-Datenlimit für Arbeitsspeicher (`/var/lib/rumahl/app-memory.json`,
  API `/api/v1/shell/apps/{id}/memory`). Ohne eigenes Limit gilt automatisch
  das gesamte App-Budget (RAM abzüglich OS-Reserve); Administratoren können
  in den App-Einstellungen ein eigenes Startlimit zwischen 64 MiB und dem
  App-Budget setzen oder auf „Automatisch“ zurücksetzen.
- **Live-Anpassung ohne Neustart:** Änderungen werden sofort über
  `docker container update --memory … --memory-swap …` auf laufende
  Container angewandt (cgroup-v2-Memory-Controller), ohne die App neu zu
  starten. Multi-Service-Apps (z. B. Immich) teilen sich ihr App-Budget
  gleichmäßig auf ihre Service-Container auf. Das Speicherlimit ist nicht Teil
  des Container-Fingerprints; bestehende Installationen werden beim nächsten
  Start/Update direkt angepasst statt neu erstellt.
- **ZRAM-Swap:** `rumahl-zram.service` richtet beim Booten `/dev/zram0` als
  komprimierten Swap mit LZ4 ein (standardmäßig 50 % des RAMs, maximal 8 GiB,
  Priorität 100) und läuft vor Plattform-, Supervisor- und Docker-Diensten.
  `zramctl` ist im Image enthalten. Einstellungen → System → Hardware zeigt
  RAM- und Swap-/ZRAM-Auslastung an.


## Stand v31 – Schutz der rumahl-OS-Dienste vor Speicherdruck

- **Feste OS-Reserve:** 25 % des physischen RAMs, mindestens 512 MiB und
  höchstens 2 GiB, bleiben außerhalb des App-Budgets. Kein App-Limit und kein
  automatisches Limit kann diese Reserve belegen; das Limit wird bei kleinerem
  RAM oder geänderter Hardware automatisch neu begrenzt. Die App-Ansicht zeigt
  die reservierte Menge transparent an.
- **OOM-Rangfolge:** Die Kern-Dienste (Plattform, Shell, Runtime-Supervisor,
  Host-Broker, Recovery, Setup-Screen, Docker, Nginx, Networkd, Resolved und
  Journald) laufen mit `OOMScoreAdjust=-900`; App-Container werden mit
  `--oom-score-adj 500` erstellt. Bei einem unerwarteten hostweiten
  Speicherengpass opfert der Kernel daher zuerst einen App-Container, nicht
  rumahl OS.
- **Reclaim-Schutz:** Die Kern-Dienste haben `MemoryMin`/`MemoryLow`-Werte,
  damit der Kernel unter Speicherdruck zuerst App-Cache verdrängt und die
  OS-Dienste nicht auslagert oder drosselt. Die App-Limits selbst wirken
  ausschließlich in den jeweiligen Container-cgroups; rumahl OS-Dienste werden
  davon nicht begrenzt.
- **ZRAM bleibt OS-freundlich:** Der komprimierte Swap ist auf 50 % des RAMs
  (max. 8 GiB) begrenzt und wird vor den App-Diensten aktiviert; die
  OS-Reserve und die Reclaim-Prioritäten schützen die Kern-Dienste auch bei
  aktivem ZRAM.


## Stand v32 – Dynamische RAM- und Speicherbudgets

- **RAM ohne künstliche Obergrenze:** Der Automatikmodus nutzt das komplette
  App-Budget (RAM abzüglich OS-Reserve, ohne 8-GiB- oder 50-%-Deckel). Apps,
  die mehr als 16 GiB benötigen, laufen auf entsprechend ausgestatteten
  Geräten ohne manuelle Anpassung; die OS-Reserve bleibt weiterhin geschützt.
- **Vergessene RAM-Limits wachsen automatisch:** Ein manuell gesetztes
  kleineres RAM-Limit ist eine weiche Startgrenze. Erreicht eine laufende App
  75 % davon, hebt der 5-Sekunden-Monitor das Limit automatisch an (Verdopplung
  mit Mindest-Headroom, gedeckelt durch das App-Budget) und wendet es sofort
  per `docker container update` ohne Neustart an. So kann ein vergessenes
  Limit keine App dauerhaft ausbremsen.
- **Dynamischer App-Speicher:** Das effektive App-Speicherbudget wird live aus
  dem Dateisystem berechnet: bereits genutzter Speicher plus frei verfügbarer
  Platz abzüglich einer OS-Reserve von 5 % (mindestens 512 MiB, maximal 4 GiB).
  Die frühere feste 16-GiB-Grenze ist nur noch ein Mindestbudget; ein
  Speicher-Policy-Wert wird live aufgelöst und kann das dynamische Budget nicht
  unterschreiten. Wächst die Datenpartition online (`rumahl-grow-data`), steigt
  das Budget sofort mit. Die App-Ansicht zeigt den Hinweis „wächst automatisch“
  und die API liefert `dynamic: true`.
- **Weiterhin fail-closed:** Ist die Policy nicht lesbar (Wert 0), bleiben
  Start und API gesperrt; die OS-RAM-Reserve, `OOMScoreAdjust`-Rangfolge und
  `MemoryMin`/`MemoryLow`-Schutzwerte aus v31 bleiben unverändert aktiv.


## Stand v33 – A/B-Systemupdates, Schema-Backup, Rollback und Release-Zweige

- **A/B-Image:** Das UEFI-Image enthält zwei schreibgeschützte Root-Slots
  (`root_a`, `root_b`), zwei Kernel auf der Boot-Partition (`bzImage-a`,
  `bzImage-b`) und einen GRUB-Environment-Block (`pending`, `fallback`,
  `tries`). GRUB zählt Boot-Versuche herunter und fällt nach drei
  fehlgeschlagenen Versuchen automatisch auf den letzten bestätigten Slot
  zurück; der QEMU-Entwicklungsbuild bleibt unverändert.
- **Signierte Update-Bundles:** `rumahl-update-bundle` erzeugt
  `rumahl-update-*.tar.zst` mit signiertem Manifest (Ed25519 über
  `rumahl-update.json`), SHA-256/Schema-/Mindestversionsangaben sowie
  komprimiertem Rootfs und Kernel. Der Root-Helfer
  `/usr/lib/rumahl/system-update` prüft Signatur, Vertrauensspeicher,
  Payload-Hashes, Architektur, Version, Schema-Bereich, Slots und Boot-Platz,
  bevor er den inaktiven Slot schreibt. Bundle-Erzeugung:
  `platform-buildroot/image/make-update-bundle.sh`.
- **Migration und Rollback:** Vor jedem Update werden alle Zustandsdatenbanken
  mit `rumahl-platform-service backup-databases` konsistent gesichert. Der
  `rumahl-update-boot.service` läuft vor Plattform/Login und stellt bei einem
  GRUB-Fallback die Datenbank-Snapshots wieder her, auch wenn der neue Slot
  bereits auf ein neueres Schema migriert hatte. Ein Watchdog prüft nach dem
  Boot, ob die neue Slot gesund bestätigt wurde, und rollt sonst automatisch
  zurück. Manuelles Rollback ist über die Update-Ansicht und den Host-Broker
  möglich.
- **Major vs. Patch wählbar:** Die Update-Prüfung listet getrennt den neuesten
  Patch der aktuellen Minor-Linie, die neueste Version der aktuellen
  Major-Linie und die neueste Gesamtversion (inkl. neuem Major Release). Die
  aktuelle Major-Linie wird empfohlen und automatisch heruntergeladen; ein
  Major-Sprung bleibt eine bewusste Auswahl. Die installierte Version wird aus
  `/etc/rumahl/os-version` gelesen.
- **Build-Integration:** `stage.py`/`build.sh` bauen und stagen den
  System-Update-Helfer, das Update-Vertrauensarchiv, die Boot-/Watchdog-Units
  und `/etc/rumahl/os-version`; `BR2_PACKAGE_ZSTD`, `BR2_PACKAGE_MTOOLS` und
  `loadenv` in GRUB sind aktiviert. Der Host-Broker nutzt das korrekte
  Download-Verzeichnis `/var/lib/rumahl/system-updates` und hat Schreibzugriff
  auf `/var/lib/rumahl-update`.


## Stand v34 – A/B-Bootfähigkeit gehärtet

- **GRUB-Module:** `test` (`[`/`test`) und `loadenv` (`load_env`/`save_env`)
  sind fest in `bootx64.efi` eingebaut; `build.sh` bereinigt den GRUB-Paketbuild,
  damit eine geänderte Modulliste nicht aus einem gecachten Image weiterlebt.
  Der QEMU-Boot-Test zeigte zuvor, dass ohne diese Module das Boot-Environment
  nicht gelesen und Slot B statt A gewählt wurde.
- **Boot-Verzögerung:** `rumahl-update-wait.sh` wartet beim frühen Boot kurz
  auf die udev-Partitionslabels `boot`, `root_a` und `root_b`, bevor der
  Update-Helfer den GRUB-Environment-Block schreibt.
- **Polling & Parser:** Der UI-Status liest den Zustand aus `state.json` statt
  bei jeder 5-Sekunden-Abfrage `mcopy` aufzurufen; der GRUB-Env-Parser
  überspringt die Kommentarzeile von `grub-editenv`; die empfohlene
  Update-Auswahl bevorzugt den Patch der aktuellen Minor-Linie vor Minor/Major.
- **Watchdog:** Der Health-Watchdog stoppt Writer synchron, bevor er die
  Datenbank-Snapshots wiederherstellt; Rollback und Watchdog schreiben vor dem
  Reboot das Lifecycle-Intent `restarting`.


## Stand v35 – Bugfix-Runde & privater Dev-Update-Server

- **Immich/Mealie-Datenmessung:** Die App-Speichermessung läuft auf dem Gerät
  jetzt über den privilegierten `rumahl-host-config`-Broker (`app-storage-usage`,
  `--apps-root /apps`). Der Broker liest nur Metadaten (`symlink_metadata`,
  keine Datei-Opens, keine Symlink-Verfolgung) und kann damit auch
  Container-Verzeichnisse mit `0700`/`0600`-Dateien fremder UIDs messen, an
  denen der unprivilegierte Platform-Service zuvor mit
  `the app's data usage could not be measured` scheiterte. Der lokale Walker
  bleibt als Entwicklungs-Fallback erhalten.
- **Schnellere Installation & robuste Fortschrittsanzeige:** Der
  `/api/v1/shell/apps/import`-Endpunkt validiert den Paket-Upload ohne große
  Base64-Dekodierung und startet die Operation sofort; JSON-Parsing und
  Base64-Dekodierung der Paketdateien laufen im Hintergrund-Thread. Die
  Shell wartet zusätzlich zum Live-Ereignis mit einem langsamen Fallback-Poll
  (1,2 s), damit ein verpasstes Ereignis den Abschluss nicht blockiert.
- **Installations-UI:** Desktop und Launcher zeigen während der Installation
  weiterhin den App-Namen (darunter Status und Prozent), ergänzt um eine
  Abschluss-Animation mit Häkchen-Badge. Die App-Reihenfolge folgt der
  Installationszeit (UUIDv7), sodass eine neu installierte App ihren Platz
  beim Wechsel vom Installations- zum normalen Icon nicht wechselt.
- **Stabile IP-Adresse:** `/etc/machine-id` wird jetzt zusätzlich im
  persistenten `/etc`-Overlay (`/var/lib/rumahl/linux-auth/etc/machine-id`)
  gespeichert und mit `/var/lib/rumahl-host/machine-id` synchronisiert, bevor
  das Overlay gemountet wird. Die physische MAC bleibt unverändert
  (`MACAddressPolicy=keep`), und `rumahl-network-config` sowie der Host-Broker
  verwenden eine einmalig persistierte DHCPv4-Client-ID
  (`/var/lib/rumahl-host/dhcp-client-id`, `ClientIdentifier=0x…`) plus
  `RequestAddress` aus der zuletzt verwendeten IPv4. Damit bleibt der Lease
  auch dann stabil, wenn eine Netzwerkkarte keine feste Hardware-MAC hat.
- **Files & App-Icons:** Ordner unter `/apps/<appId>` zeigen in Files jetzt das
  echte App-Icon des installierten Store-App-Eintrags statt des generischen
  Ordner-Icons (gleiches gilt für die Listenansicht). App-Icons auf Desktop,
  Launcher und in Files nutzen dieselbe getönte Icon-Kachel und denselben
  18%-Innenabstand für transparente Logos wie Einstellungen und App Store,
  statt das Bild randlos auf maximale Größe zu strecken.
  Zusätzlich löst `AppIcon` das echte Store-Icon jetzt überall aus dem
  persistenten Icon-Cache auf – auch in Einstellungen → Updates, Activitys,
  Aktivitätsmanager, App-Listen und Store-Installationsprotokollen. Die
  Icon-Hydration nutzt alle aktivierten Store-Quellen; Update-Prüfungen
  aktualisieren den Icon-Cache aus den passenden Store-Einträgen.
- **Privater Dev-Update-Server:** `build.sh --update-server URL` backt eine
  read-only Update-Quelle nach `/etc/rumahl/update-server` (nur `http(s)` mit
  literaler privater IP; Hostnamen, öffentliche IPs, Zugangsdaten, Pfade und
  Query/Fragment werden im Build abgelehnt). Die URL ist weder über UI noch
  über Umgebungsvariablen änderbar; das Dev-Image erlaubt Updates von dieser
  Quelle trotz `--os-channel dev`. Der Client lädt `/releases.json` und
  erzwingt, dass jede Bundle-URL auf demselben privaten Origin bleibt.
  `scripts/rumahl-dev-update-server.py --directory updates --port 3400` liefert
  signierte `rumahl-update-*.tar.zst`-Bundles ohne Neustart aus (optional mit
  `.json`-Sidecar für Titel/Notizen/Channel). Bau-Beispiel für diese Maschine:

  ```sh
  platform-buildroot/image/build.sh \
    --defconfig rumahl_x86_64_uefi_defconfig \
    --output buildroot/uefi-output \
    --artifacts buildroot/uefi-artifacts \
    --os-version 1.0.0 --os-channel dev \
    --update-server http://192.168.2.8:3400 \
    --update-trust-store /path/to/update-dev-trust.json \
    --trust-store platform-buildroot/deployment/package-trust-store.json
  ```

  Der Dev-Update-Server läuft auf dem anderen PC (`192.168.2.8`) und liest
  neue Bundles direkt aus seinem Verzeichnis; ein neues Image muss dafür nicht
  geflasht werden, solange das Gerät einmal mit dieser Update-Quelle gebaut
  wurde.


## Stand v35 – Nachtrag: Release-Automatik, Update-Ketten & Container-Volumes

- **Automatische GitHub-Releases:** Ein Push eines Tags `v*` baut jetzt das
  UEFI-A/B-Image, erzeugt mit `build.sh --update-key` automatisch das signierte
  `rumahl-update-<version>.tar.zst` (inkl. automatisch abgeleitetem
  Update-Trust-Store aus demselben Signaturschlüssel) und veröffentlicht ein
  GitHub Release mit Update-Bundle, komprimiertem Disk-Image
  (`rumahl-os-<version>-x86_64.img.zst`) und `SHA256SUMS`. Der
  Workflow benötigt das Repository-Secret `RUMAHL_UPDATE_SIGNING_KEY` (JSON
  des `rumahl-update-bundle`-Keystores). Die Release-Beschreibung – und damit
  der in Einstellungen → Updates angezeigte Update-Text – kommt aus der
  annotierten Tag-Nachricht (`git tag -a v1.0.0 -m "..."`), alternativ aus
  `RELEASE_NOTES.md`, sonst aus der letzten Commit-Nachricht.
- **Update-Bundles im Build:** `build.sh` kennt zusätzlich `--update-key`,
  `--update-channel`, `--update-min-installed-version`,
  `--update-schema-version` (Standard: `SCHEMA_VERSION` aus dem Quellcode) und
  `--update-min-schema-version` (Standard 1). Mit `--update-key` werden
  Trust-Store und Bundle automatisch erzeugt; `rumahl-update-bundle
  --write-trust-store FILE --keystore FILE` erzeugt den passenden Trust-Store
  separat. Das vollständige Disk-Image wird für GitHub Releases als `.img.zst`
  komprimiert, weil GitHub keine 23-GB-Rohimages als Release-Asset annimmt.
- **Automatische Update-Ketten:** Einstellungen → Updates bietet den Schalter
  „Updates automatisch nacheinander installieren“ (Standard aktiv). Wird eine
  Zielversion gewählt und installiert, speichert die Plattform das Ziel in
  `/var/lib/rumahl/system-updates-chain.json` (0600) und installiert über die
  folgenden automatischen Neustarts hinweg jeweils die niedrigste neuere
  Release-Version bis zur Zielversion. Jeder Zwischenschritt nutzt denselben
  signierten A/B-Helfer, Schema-Migration, Backup und Bestätigung; Fehler oder
  manuelles Rollback/Kanalwechsel brechen die Kette sauber ab. So lassen sich
  auch Geräte mit mehreren fehlenden Zwischenversionen automatisch auf den
  aktuellen Stand bringen.
- **Container-Service-Volumes:** Der Runtime-Supervisor scheiterte bei
  Multi-Service-Apps (z. B. Immich/Mealie) beim Vorbereiten der Service-Volumes
  mit `container service storage preparation failed: Operation not permitted
  (os error 1)`, weil er als unprivilegierter Dienst `chown` auf die Volumes
  anwenden muss. Die Unit erhält dafür ausschließlich die Ambient-Capabilities
  `CAP_CHOWN`, `CAP_FOWNER` und `CAP_DAC_OVERRIDE`; zusätzlich werden
  Service-App-Verzeichnisse mit Setgid-Bit und passender Gruppe angelegt bzw.
  repariert. Die Container selbst bleiben bei `--cap-drop ALL` +
  `no-new-privileges`.


## Stand v37 – Update-Bundle-Fix (bundle-corrupt) & robuste Extraktion

- **Ursache `bundle-corrupt` behoben:** `valid_bundle_name` schloss die beiden
  reservierten Steuerdateien `rumahl-update.json` und
  `rumahl-update.sig.json` aus (sie sollten nur als Nutzlastnamen verboten
  sein). Die Prüfung lief aber über *alle* Archiveinträge, sodass jedes
  gültige Bundle sofort mit `unsafe archive path` abgelehnt wurde. Die
  Eintragsprüfung erlaubt nun genau diese beiden reservierten Dateien und
  validiert alle übrigen Einträge als sichere einteilige Nutzlastnamen;
  Duplikate und falsche Eintragszahlen werden abgelehnt.
- **Speicher- und robustere Extraktion:** Das äußere `.tar.zst` wird nicht
  mehr in eine temporäre `archive.tar` entpackt. `zstd -dc | tar` streamt
  direkt in das private Arbeitsverzeichnis (erst Listing/Validierung, dann
  Extraktion mit `--no-same-owner --no-same-permissions`), wodurch rund
  220 MB zusätzlicher temporärer Platz entfallen und ein volles Datenvolumen
  nicht mehr fälschlich als beschädigtes Bundle erscheint. Vor dem Entpacken
  prüft der Helfer den freien Platz; `ENOSPC` wird als `storage-full`
  gemeldet, zstd/tar-Fehlerdetails werden mitgeliefert.
- **Diagnose in der UI:** Fehlercodes und Details des Update-Helfers werden
  über `error`/`errorDetail` bis in die Update-Ansicht durchgereicht und dort
  EN/DE verständlich übersetzt (inkl. Detailangabe), statt nur den rohen Code
  anzuzeigen. Der Host-Broker liefert bei Helferfehlern zusätzlich dessen
  stderr.
- **Tests:** Der Extraktionstest prüft jetzt die gestagten komprimierten
  Nutzlasten und das Stream-Entpacken; ein neuer Test führt `apply` mit
  signiertem Bundle, FAT-Boot-Partition, GRUB-Environment und regulären
  Slot-Dateien aus. Zusätzlich wurde das echte Dev-Bundle `1.0.1` auf der
  Build-Maschine vollständig durch `apply` geschrieben (Slot B, GRUB
  `pending=B`, Version `1.0.1`).


## Stand v38 – Release-Einstellungen, Update-Zentrum & Paketfortschritt

- **Release-Einstellungen:** Neuer Bereich Einstellungen → System →
  „Software-Releases“ (`ReleaseSettings`) für Kanal (Stable/Beta),
  automatischen Download und sequenzielle Update-Ketten. Einstellungen sind
  gesperrt, solange eine Update-Operation läuft, und werden erst beim
  Speichern übernommen.
- **Update-Zentrum:** Überarbeitete Update-Ansicht mit Ansichten für alle
  Updates, System, Apps und Themes, echten Fortschritten für Download,
  Installation und Vorbereitung, Admin-Prüfung sowie Statusabfrage im
  1-Sekunden-Takt während laufender Operationen. Der zuletzt angezeigte
  Download-Fortschritt bleibt bei Zwischenantworten erhalten.
- **Einheitlicher Paketfortschritt:** Store- und App-Updates nutzen eine
  gemeinsame Statusanzeige (`install-status`) von „Paket wird geladen“ über
  Download und Übertragung bis zur Installationsphase; die Installations- und
  Aktualisierungsanzeige in Store, Desktop, Launcher und Update-Liste nutzt
  dieselben Statuslabels.
- **Store-Streaming:** Store-Downloads können gestreamt werden
  (`store.rs` mit `stream=true`, Größenlimit und Content-Length), damit
  Fortschritt und Abbruch ohne vollständiges Zwischenspeichern möglich sind.
  Download-Status meldet zusätzlich `finalizing` für Prüfsumme/Übernahme.


## Stand v39 – Setup-Erreichbarkeit, Wachstum-Job & ASCII-Logo

- **Setup nicht mehr durch Boot-Jobs blockiert:** `rumahl-grow-data-online`
  wurde versehentlich direkt in `multi-user.target` aktiviert (statt nur über
  seinen Timer). Dadurch war der Online-Grow-Job Teil des Boot-Vorgangs, konnte
  die Konsole mit „A start job is running … (9s / 30s)“ überlagern und durch
  wiederholte NVMe-/SATA-Rescans I/O und Setup blockieren. Der Service wird
  jetzt ausschließlich vom Timer gestartet, läuft erst nach `multi-user.target`
  und wird während des Setups (`.provisioned` fehlt) übersprungen. Online-Prüfungen
  sind auf einen 30-s-Takt begrenzt, Rescans sind auf 5 s begrenzt und
  virtio-Blöcke werden nicht unnötig rescannt.
- **Setup sofort erreichbar:** `rumahl-hosts.service` wartete auf
  `network-online.target` (inklusive `systemd-networkd-wait-online`). Auf Geräten
  mit weiteren/offline Schnittstellen konnte nginx dadurch lange blockiert
  bleiben, obwohl der Setup-Screen bereits eine Adresse zeigte. Der Dienst läuft
  nun direkt nach `systemd-networkd`; ein neuer 2-s-Timer
  (`rumahl-hosts-refresh`) aktualisiert Host-Allowlist und Geräteadressen
  laufend. `rumahl-host-config` überwacht die Adressdateien und erneuert bei
  Änderungen automatisch TLS-Zertifikat (IP-SANs). Der nginx-Reload sendet dem
  Master-Prozess direkt `SIGHUP` (statt sich auf `systemctl reload` aus dem
  eingeschränkten Broker-Sandbox zu verlassen), sodass neue Zertifikate und
  Host-Allowlists sofort ausgeliefert werden.
- **ASCII-Logo korrigiert:** Der Setup-Screen zeigt jetzt das vollständige,
  korrekt geschriebene „rumahl“-Logo (Standard-Figlet-Buchstaben `r u m a h l`)
  statt der bisherigen fehlerhaften Buchstabenfolge.


## Stand v40 – HTTP 421 nach Setup & wiederholter Konsolentext

- **421 nach dem Setup behoben:** Das Platform-Gateway prüfte Host- und
  Origin-Header gegen eine beim Start eingefrorene Adressliste. Wenn nach dem
  Setup-Neustart die IP erst nach dem Start des Platform-Dienstes per DHCP
  bekannt wurde, lieferte nginx die Seite zwar aus, das Gateway antwortete
  aber dauerhaft mit `421 Misdirected Request`. `GatewayConfig` akzeptiert
  jetzt zusätzlich die laufend von `rumahl-hosts.sh` gepflegten Dateien
  `/run/rumahl/hosts` und `/run/rumahl/ips` (dynamische Host- und
  Origin-Prüfung, inklusive IP-Literalen und IPv6 in Klammern). Neue Adressen
  und der im Setup gewählte Gerätename funktionieren damit ohne Neustart.
- **Konsolentext nicht mehr wiederholt:** Das Login-Banner wird ausschließlich
  vom einmaligen `rumahl-hosts.service` beim Boot ausgegeben; der separate
  2-s-Refresh-Timer läuft mit `RUMAHL_HOSTS_PRINT_BANNER` nicht gesetzt und
  schreibt nie auf die Konsole. „Sign in from a browser.“ erscheint damit
  genau einmal pro Boot.


## Stand v41 – Terminal: kein Zweit-Login, Zwischenablage, Tasten & Farben

- **Kein erneuter Login:** Das native Terminal nutzt die bereits angemeldete
  rumahl-OS-Sitzung. Die zusätzliche Passwortabfrage im Terminal-Startbildschirm
  und die erneute Passwortprüfung im WebSocket-Handshake wurden entfernt;
  native Tabs starten direkt mit dem eigenen Linux-Konto.
- **Kopieren & Einfügen:** Das Terminal unterstützt `Strg/Cmd+C` bei markiertem
  Text (ohne Auswahl bleibt `Strg+C` weiterhin SIGINT), `Strg/Cmd+V`,
  `Strg+Shift+C/V`, `Einfg`-Varianten sowie das native Browser-Paste-Event.
  Große Einfügungen werden in 8-KB-Frames aufgeteilt.
- **Tab & Sondertasten:** `Tab`/`Shift+Tab` bleiben im Terminal (kein
  Browser-Fokuswechsel); Pfeiltasten, Home/End, Entf, Einfg und Funktionstasten
  werden zuverlässig an die PTY gesendet.
- **Farben & Hilfe:** `/etc/profile.d/rumahl-shell.sh` setzt `TERM`, `COLORTERM`,
  `LS_COLORS` und eine farbige Prompt für `/bin/sh`; der `help`-Aufruf der
  nativen Shell verweist auf die rumahl-CLI. `rsh` zeigt alle rumahl-Befehle
  inklusive `install`, `list`, `search`, `remove`, `start`, `stop`, `update`,
  `run`, `info`, `version`, `whoami` und `cli` farbig an; auch die
  Sandbox-Shell erhält eine farbige Prompt.
- **Weitere aktuelle Quelländerungen:** Die seit dem letzten Build ergänzten
  Änderungen an Update-/Installationsfortschritt, Aktivitätsjournal,
  Diagnoseansicht, Docker-Stack und Journal-Konfiguration sind im Image und
  Update-Bundle enthalten.


## Stand v42 – Stabile DHCP-IP & bewusster Neustart nach Setup/Update

- **IP-Adresse bleibt über Neustarts stabil:** `rumahl-network-config.sh`
  schrieb die angepassten DHCP-Profile bisher nach `/run/systemd/network/`.
  Dort wurden sie von den unveränderten `/etc/systemd/network/20-wired.network`
  bzw. `20-wireless.network` aus dem Root-Image verdeckt (systemd-networkd gibt
  `/etc` Vorrang), sodass die persistente `ClientIdentifier=0x…`- und
  `RequestAddress=…`-Konfiguration nie wirksam wurde. Die gepatchten
  Standardprofile werden jetzt in das beschreibbare persistente `/etc`-Overlay
  geschrieben; die unveränderten Vorlagen werden aus dem Lower-Bind-Mount
  gelesen, sodass OS-Updates neue Netzwerkvorgaben weiterhin übernehmen.
- **Kein automatischer Neustart nach dem Setup:** Die Einrichtung markiert das
  Gerät sofort als bereit, synchronisiert das Linux-Konto direkt und zeigt
  „Zur Anmeldung“ sowie einen separaten „Gerät neu starten“-Button. Erst ein
  Klick auf den Button löst den Neustart aus; die Seite wartet anschließend,
  bis das Gerät wieder erreichbar ist.
- **Kein automatischer Neustart nach Systemupdates:** Nach dem Schreiben in
  den inaktiven Slot (auch bei sequenziellen Update-Ketten und manuellem
  Rollback) rebootet die Plattform nicht mehr eigenmächtig. Die Update-Ansicht
  zeigt „Neustart erforderlich“ mit dem Button „rumahl OS neu starten“; beim
  Klick wird der Neustart über den privilegierten Host-Broker ausgelöst und das
  Frontend wechselt auf die Neustart-/Wiederanlaufanzeige, die automatisch
  prüft, wann rumahl OS wieder läuft, und dann zur Oberfläche zurückkehrt.
  Nach dem Neustart setzt eine aktive Update-Kette ihren nächsten Schritt fort.


## Stand v43 – Fortlaufende Dev-Update-Versionen (1.0.2, 1.0.3, …)

- **Neues Hilfsskript `scripts/rumahl-dev-release.py`:** erzeugt aus dem
  aktuell gebauten Rootfs automatisch die nächste signierte
  Dev-Update-Version (Standard: höchste vorhandene Version + 1 Patch), patcht
  `/etc/rumahl/os-version`, setzt `minInstalledVersion` auf die vorherige
  Version, signiert mit dem Dev-Key und schreibt die passende
  Update-Server-Sidecar-Datei (`title`, `body`, `channel`). So lassen sich
  fortlaufend `1.0.2`, `1.0.3`, … ohne Neubau des kompletten Images erzeugen;
  der Dev-Update-Server erkennt neue Bundles ohne Neustart.
- **Version 1.0.2:** Das UEFI-Image und das signierte Bundle wurden mit
  `--os-version 1.0.2 --update-min-installed-version 1.0.1` gebaut. Der
  Dev-Update-Server liefert damit neben `1.0.1` auch `1.0.2`; Geräte mit
  installierter `1.0.1` sehen das Update auf `1.0.2` und können die
  sequenzielle Kette von älteren Ständen weiterhin über `1.0.1` → `1.0.2`
  testen.


## Stand v44 – Settings-Kopf im Light Mode & Update-Download löschen

- **Settings-Kopf beim Scrollen:** Der fixierte Seitenkopf in den Einstellungen
  verwendet im Light Mode jetzt eine nahezu deckende, helle Fensterfläche statt
  des stark transparenten Sidebar-Materials. Dadurch scheinen gescrollte
  Inhalte/Wallpaper nicht mehr durch und die Farbe bleibt konsistent.
- **Heruntergeladenes Systemupdate löschen:** Neuer Endpunkt
  `POST /api/v1/shell/system-updates/discard` entfernt das heruntergeladene
  Update-Bundle und setzt den Download-Status zurück. In den Update-Einstellungen
  erscheint bei einem fertigen Download der Button „Download löschen“ / „Delete
  download“; danach kann das Update erneut geladen werden. Laufende Downloads,
  Installationen und Update-Ketten werden dabei nicht unterbrochen.


## Stand v45 – Mehrcontainer-Apps: Kommunikation innerhalb des App-Stacks

- **Ursache Immich-/Mehrcontainer-Fehler:** Die pro App-Installation
  angelegten Docker-Netze wurden mit
  `com.docker.network.bridge.enable_icc=false` erstellt. Dadurch konnten
  Container desselben App-Stacks nicht miteinander kommunizieren; Immichs
  App-Container lief wiederholt in `CONNECT_TIMEOUT database:5432`, obwohl
  PostgreSQL und Valkey liefen. Da jede Installation bereits ihr eigenes
  Netz besitzt und Apps untereinander über getrennte Netze isoliert bleiben,
  erlauben die Installationsnetze jetzt die Kommunikation zwischen den
  Containern desselben Stacks (`enable_icc=true`). Das globale
  `rumahl-apps`-Netz und die Prüfung des Supervisors bleiben unverändert
  restriktiv.
- **Automatische Migration:** Bestehende App-Netze aus älteren Builds mit
  `enable_icc=false` werden beim nächsten Vorbereiten erkannt und – sofern
  keine Container mehr daran hängen – automatisch neu angelegt. Eigene
  Netz-Optionen, Labels und der Egress-Modus (`--internal` ohne
  Netzwerkfreigabe) bleiben erhalten.


## Stand v46 – Geteilte Dienst-Container (Shared Services)

- **Shared-Service-Metadaten bleiben erhalten:** `serviceKind`, `sharing`,
  `sharingEnv`, `minVersion`, `fixedVersion` sowie der `app.service`-Block
  eines Anbieter-Pakets werden im Kernmodell, im Supervisor-Protokoll und im
  persistenten Plattform-Snapshot gespeichert (bisher nur validiert und
  verworfen).
- **Automatische Provider-Auswahl:** Installierte Dienst-Apps wie
  `service.postgresql`, `service.valkey`, `service.mariadb` usw. werden als
  geteilte Provider erkannt. Eine App mit passendem `serviceKind` (z. B.
  Mealie mit PostgreSQL, Immich/Paperless mit Valkey) nutzt bevorzugt einen
  laufenden kompatiblen Provider, sonst die neueste installierte passende
  Version gemäß `minVersion`/`fixedVersion`. Ohne Provider startet weiterhin
  die private Kopie des Dienstes.
- **Netzwerkzugriff für alle nutzenden Apps:** Der Provider-Container wird in
  das private Netz jeder nutzenden App eingebunden und erhält dort den
  Dienst-Alias der App (`database`, `cache`). Die App startet ohne eigene
  Kopie dieses Dienstes; ihre Container können den geteilten Container über
  denselben Hostnamen wie zuvor erreichen. Die Netze verschiedener Apps
  bleiben voneinander getrennt.
- **Automatische Datenbank-Einrichtung:** Für geteilte PostgreSQL-,
  MariaDB- und MySQL-Provider legt der Runtime-Supervisor bei der Aktivierung
  je App Datenbank und Benutzer mit den in der App deklarierten Zugangsdaten
  idempotent an. Geteilte Valkey-/Redis-Provider werden ohne eigene Kopie
  direkt als Cache genutzt.
- **Aufräumen:** Beim Entfernen einer App werden geteilte Provider-Container
  sauber vom App-Netz getrennt, bevor das Netz gelöscht wird.


## Stand v47 – App-Start nach Update (Fingerprint-Kompatibilität)

- **Ursache „alle Apps starten nicht mehr“ nach 1.0.5:** Der Runtime-Fingerprint
  für bestehende Container wurde in v46 um Shared-Service-Felder erweitert,
  auch wenn eine App gar keine geteilten Dienste nutzt. Dadurch passten die
  gespeicherten Container-Labels älterer Installationen nicht mehr zum neu
  berechneten Fingerprint; die Aktivierung wurde als Konflikt abgelehnt.
- **Fix:** Standard-Service-Metadaten und leere Shared-Service-Listen verändern
  den bisherigen Fingerprint nicht mehr. Zusätzlich werden Container-Labels aus
  dem 1.0.5-Stand (v46-Fingerprint) weiter akzeptiert. Bestehende Apps starten
  nach dem Update ohne Neuinstallation; neue Shared-Service-Bindungen ändern
  den Fingerprint weiterhin wie vorgesehen.


## Stand v48 – Mobile Optimierung Activity & Activity Manager

- **Activity-App (Protokoll):** Auf Smartphones werden Kanalauswahl und
  Ereignisfilter als vollbreite, touchfreundliche Auswahlfelder dargestellt.
  Filterformular einspaltig, Schaltflächen mit 44-px-Zielen, Ereignisliste als
  Karten mit Titel/Beschreibung oben und Metadaten darunter, Diagnose-Buttons
  als Zweispaltenraster. Protokollkanäle (System, Container, Apps, Vorgänge)
  nutzen dieselben Karten und eine mobile Werkzeugleiste.
- **Activity Manager:** Mobile Kopfzeile kompakt, Seiten ohne permanente
  Desktop-Tabellen: Prozesse, Programme und Hintergrunddienste werden als
  Karten mit `data-label`-Feldern dargestellt. Prozesse erhalten mobile
  Filter- und Sortierauswahl (Sortierung bleibt so auch ohne Tabellenkopf
  erreichbar), Aktionen und Filter sind als große Touch-Ziele angeordnet.
  Übersicht, Speicherbanner, Auslastungsdiagramme, Kernwerte und
  Programmkarten sind für schmale Displays kompakter und einspaltig/ zweispaltig
  umgebrochen.
- **Kleinere Detailanpassungen:** `Table`-Zellen tragen `data-label` für
  mobile Kartenansichten; neue i18n-Schlüssel `tasks.sort` (EN/DE);
  Activity/Task-Tabellen bleiben auf Desktop unverändert.


## Stand v50 – Sitzungen mit Geräte-, Browser-, IP- und MAC-Details

- **Client-Erfassung beim Login und bei API-Anfragen:** Der Browser-User-Agent
  und die Client-IP (aus dem vertrauenswürdigen Nginx-Header `X-Real-IP`)
  werden beim Anmelden mit der Sitzung gespeichert. Authentifizierte Anfragen
  aktualisieren die zuletzt gesehene Zeit sowie IP/MAC (maximal einmal pro
  30 Sekunden pro Sitzung); die MAC-Adresse wird aus der Kernel-ARP-Tabelle
  (`/proc/net/arp`) zur Client-IP aufgelöst, wenn der Client im lokalen Netz
  liegt.
- **Persistenz:** Neue Tabelle `session_client` in `accounts.sqlite` mit
  User-Agent, IP, MAC und Aktualisierungszeit; bestehende Sitzungen bleiben
  kompatibel und zeigen zunächst „Unbekanntes Gerät“.
- **Sitzungsansicht (Konto & Administration):** Jede Sitzung zeigt ein
  Geräte-Icon, Gerät/Betriebssystem (z. B. iPhone + iOS, Windows-PC, Mac,
  Android), Browser samt Version (Chrome, Safari, Firefox, Edge, Samsung
  Internet …), letzte IP und MAC-Adresse sowie weiterhin zuletzt gesehen,
  Ablauf, Status und Widerrufen. Responsive Kartenansicht auf schmalen
  Displays.
- **Parser & Tests:** Neuer User-Agent-Parser `session-device.ts` mit
  Unit-Tests; Backend-Test prüft die Erfassung von User-Agent, IP und
  Client-Feldern über die Admin-Session-API; ARP-Parser getestet.


## Stand v51 – App-Icons ohne weißen Rand, weicher Settings-Kopf, Mobile-Feinschliff

- **App-Icons in Dock, Launcher, Start, Desktop und Dateien:** Die Icon-Flächen
  zeichnen keinen 1-px-Rahmen und keinen hellen Innen-Highlight mehr um echte
  App-Artwork-Bilder. Stattdessen bleibt nur ein weicher äußerer Schatten; der
  weiße/dünne Rand verschwindet damit auch bei Image-App-Icons. Ordner-Vorschauen
  und Datei-Symbole bleiben unverändert.
- **Settings-Header beim Scrollen:** Der fixierte Seitenkopf hält seine
  Geometrie in beiden Zuständen konstant und blendet die gefrostete Fläche über
  ein Pseudo-Element mit 260-ms-Opacity-Übergang ein/aus, statt Hintergrund und
  Backdrop-Filter abrupt umzuschalten. Kein Inhaltsversatz; Light-Mode-Fläche
  bleibt berücksichtigt, statische Köpfe (Dock-Einstellungen) erhalten keinen
  Sticky-Zustand, Reduced-Motion schaltet den Übergang ab.
- **Launcher-Bedienelemente auf dem Wallpaper:** Suche, Bearbeiten-Schaltfläche
  und Seitenindikator folgen jetzt der adaptiven Wallpaper-Kontrastfarbe; auf
  dunklen Wallpapern bleiben Icon und Text lesbar. Pager-Punkte und weitere
  kleine Ziele auf dem Launcher sind mobil mindestens 44 px groß.
- **Mobile Feinschliff (320–430 px, Tablet & Landscape):** Einheitliche
  44-px-Touchziele für Schaltflächen, Icon-Buttons, Segmented-/Toggle-Gruppen,
  Store-Filter/Kategorien/Karussell und Editor-Tabs; der Activity-Manager-Kopf
  blendet auf sehr schmalen Displays die Uhrzeit aus und nutzt die Kurzbezeichnung
  „Dienste“/„Services“ in der mobilen Tab-Leiste. Gespeicherte Speicherzeilen
  (Storage) kollabieren nach dem Stapeln nicht mehr auf 240-px-Flex-Höhen,
  Store-Abschnitte schrumpfen sauber auf die Viewport-Breite, und Toasts
  erscheinen auf Smartphones unterhalb der Navigationsleiste statt darüber.
- **Geprüft:** TypeScript (UI/Shell/SSR/Bridge-Client), Vite-Produktionsbuild,
  Playwright-Audit über 320/360/390/430/600/768/844-Landscape/900/1024/1280/1440 px
  für Start/Launcher, Einstellungen (inkl. Unterseiten), Store, Dateien, Editor,
  Activity Manager, Pets, Dialoge und Sitzungen.


## Stand v52 – HTTP/HTTPS-Dualbetrieb, Service-Worker-Fix & rumahl-Dateiauswahl in Apps

- **HTTP und HTTPS gleichzeitig:** Nginx stellt Shell und Apps sowohl auf Port 80
  (HTTP) als auch auf Port 443 (HTTPS) bereit. Es gibt keine Weiterleitung auf
  HTTPS und keinen HSTS-Header mehr. Pro Installation werden getrennte HTTPS-
  und HTTP-Ports vergeben; App-Rahmen-URLs, CSP, CSRF-Origins, Sitzungs-/
  Recovery-/Stream-Cookies und die App-Cookies folgen dem Protokoll des
  jeweiligen Aufrufs (`http://` bleibt HTTP, `https://` bleibt HTTPS).
- **iPhone-/PWA-Recovery:** Der Service Worker (`1.6.0`, Cache v7) übernimmt
  neue Versionen sofort (`skipWaiting`), leitet Navigationen immer zuerst ans
  Netz weiter (kein 1,8-s-Splash-Tausch mehr, der Safari in der Offline-Seite
  festhalten konnte) und wiederholt Navigations-Fetches bei WebKit-Redirect-
  Fehlern mit explizitem `redirect: follow`. Die Offline-Seite nutzt robuste
  Timeouts (Fallback ohne `AbortSignal.timeout`) und bietet „Verbindung
  zurücksetzen“ zum Abmelden/Leeren des Offline-Caches.
- **Rumahl-Dateiauswahl in Server- und Web-Apps:** Container-Apps erhalten über
  Nginx (`sub_filter` + `/_rumahl/os-file-bridge.js`) und Web-Apps über die
  HTML-Asset-Antwort ein injiziertes Brückenskript. Es fängt `input[type=file]`,
  `showPicker()` und `showOpenFilePicker()` ab, öffnet den rumahl-OS-Dateidialog
  (persönliche Dateien) und liefert die ausgewählten Dateien als echte `File`-
  Objekte an die App zurück – kein Browser-/OS-nativer Dateiselektor mehr.
- **Nginx/Buildroot:** `http_sub_module` ist in beiden Defconfigs aktiviert;
  App-Konfigurationen enthalten getrennte HTTP-/HTTPS-Listener und die
  Brückenskript-Route; `X-Forwarded-Proto` wird durchgereicht.


## Stand v53 – Webzugriff, sauberer Start/Neustart, Dateiauswahl & Limits

- **HTTP-auf-HTTPS-Umleitung optional:** Einstellungen → System → Netzwerk →
  Webzugriff bietet „HTTP auf HTTPS umleiten“ (Standard: aus). Die Einstellung
  wird im privilegierten Host-Broker gespeichert und schreibt die Nginx-
  Konfiguration für Shell und alle App-Hosts inklusive separater App-Ports um.
- **Sauberer Start, Neustart und Herunterfahren:** Nginx startet vor dem
  Plattform-Gateway und liefert eine eigenständige Startseite („rumahl OS
  startet …“), die automatisch zur Oberfläche weiterleitet, sobald der Dienst
  bereit ist. Bei Neustart/Herunterfahren werden zuerst alle Apps sauber
  beendet (Supervisor + Docker-Container mit Grace-Zeitraum), alle Browser
  landen über WebSocket/Server-Redirect auf `/recovery?reason=…` mit klarer
  Meldung („wird heruntergefahren/neu gestartet …“), und erst danach stoppt
  das OS. Die gleiche Meldung erscheint in der Offline-/Recovery-Seite.
- **Dateiauswahl & Tastatur:** Der Dateifilter zeigt bei vielen Endungen eine
  kompakte Zusammenfassung, ein mehrzeiliges Eingabefeld und umbrechende
  Endungs-Chips in einem scrollbaren Panel; der Upload-Button bleibt sichtbar.
  Escape schließt zuerst Filter/Popover/Menüs und dann den Dialog – ebenso in
  Details, Activity-Details, Sidebar, Launcher-Dialogen, Editor-Formularen und
  ui-Popover/Komponenten. CSP für Schriften (`data:`) und Inline-Styles wurde
  korrigiert, sodass die Konsole keine CSP-Fehler mehr ausgibt.
- **Persönliche Dateien:** Standardmäßig sind Dateigröße und Kontingent
  unbegrenzt (technische Obergrenze 512 MiB pro Transport); die frühere
  16-MiB-Sperre im Frontend und die 16-kB-Nginx-Grenze für
  `/api/v1/shell/fs/content` bzw. 16-MiB-Grenze für `/api/v1/files/content`
  sind behoben. Die Hilfe in Files beschreibt das realistische Verhalten.
- **Speicherlimits:** Kontingent und App-Mindestbudget stehen standardmäßig
  auf „Unbegrenzt“ und werden in GB statt MB angezeigt (leer = unbegrenzt).
  Der Speichern-Fehler in den Speicherlimits (204-Antwort ohne JSON-Body)
  ist behoben; Admin-Richtlinien zeigen „Unbegrenzt“ ebenfalls korrekt an.
- **Hinweis Service Worker:** Browser erlauben Service Worker nur in einem
  vertrauenswürdigen HTTPS-Kontext. Auf dem LAN muss dafür das Gerätezertifikat
  (`/device-ca.pem`) im Client vertraut sein; über HTTP wird bewusst kein
  Service Worker verwendet. Die Start-/Recovery-Anzeige funktioniert in beiden
  Fällen ohne Worker.


## Stand v54 – File-Selector-Design & Upload-Fix

- **File-Filter-Panel:** Das Filter-Dropdown nutzt jetzt dieselbe erhöhte
  Materialfläche wie die übrigen OS-Menüs (halbtransparente Panel-Farbe mit
  Blur, feine Kontur, 14-px-Radius; im Solid-Modus opak).
- **Filter-Textarea:** Verwendet die reguläre `RumahlTextArea` mit 10-px-Radius
  statt der pillenförmigen Input-Optik.
- **Upload-Fix:** Das persönliche Datei-Kontingent ist standardmäßig
  unbegrenzt; die Kontingentprüfung überspringt die teure/fehleranfällige
  Home-Verbrauchsmessung jetzt vollständig, solange kein Limit gesetzt ist.
  Zusätzlich gelten für den Host-Dateipfad (`/user/<name>`) jetzt ebenfalls
  512 MiB statt 16 MiB Schreib- und 2 MiB Lesegrenze.


## Stand v55 – Upload-503 (TPM-Schlüssel), Aktivitätslog

- **Upload-503 behoben:** Die Dateiinhaltsverschlüsselung verwendet den
  TPM-Schlüssel nur noch, wenn das TPM-Gerät im Dienst tatsächlich verfügbar
  ist und der Schlüssel beim Start einmal erfolgreich entsiegelt werden kann.
  Andernfalls wird automatisch ein lokaler 0600-Schlüssel unter
  `/var/lib/rumahl/keys/field.key` genutzt (wie bei den App-Einstellungen).
  Zuvor blockierte ein konfiguriertes, aber im Sandbox-Dienst nicht nutzbares
  TPM jeden neuen Dateiinhalt mit 503 Service Unavailable.
- **Aktivitätslog:** Persönliche Dateioperationen (Upload/Erstellen, Schreiben,
  Umbenennen/Verschieben, Löschen, Berechtigungen) werden jetzt explizit mit
  Dateinamen und Ergebnis (Erfolg/Fehler) protokolliert. Fehlgeschlagene oder
  verweigerte API-Aktionen bleiben im Standard-Aktivitätslog sichtbar, auch
  wenn die optionalen erfolgreichen API-Zeilen weiterhin ausgeblendet sind.
- **Hinweis Service Worker:** Browser verweigern die Registrierung eines Service
  Workers bei einem nicht vertrauenswürdigen TLS-Zertifikat (oder über HTTP).
  Das lässt sich nicht per JavaScript ignorieren; dafür muss `/device-ca.pem`
  im Client vertraut werden. Die App-Service-Worker auf den App-Ports sind
  eigene Worker der jeweiligen Container-Apps und scheitern aus demselben
  Zertifikatsgrund.


## Stand v56 – App-Uploads (Immich 413), iframe-Berechtigungen

- **Container-App-Uploads:** Der generierte App-Proxy setzt kein 64-MiB-Limit
  mehr (`client_max_body_size 0`); Uploads werden mit
  `proxy_request_buffering off` direkt an die App gestreamt. Damit funktionieren
  große Asset-Uploads in Immich und anderen Container-Apps; die App selbst
  bleibt für ihre Uploadgrenzen zuständig.
- **iframe-Permissions:** Container-App-iframes erhalten `allow` für
  `autoplay`, `fullscreen`, `pointer-lock`, `picture-in-picture`,
  `screen-wake-lock` und `focus-without-user-activation`, sodass Wake-Lock und
  Fokus-Steuerung in Apps wie Immich nicht mehr an der Permissions Policy
  scheitern.
- **Service Worker:** Die eigene Registrierung bleibt auf HTTPS mit vertrautem
  Zertifikat beschränkt (Browser-Regel); die Konsolenwarnung der Shell bei
  nicht vertrauenswürdigem Zertifikat entfällt. App-eigene Service Worker
  (z. B. Immich) müssen bei HTTPS ebenfalls das Geräte-CA vertrauen oder über
  HTTP laufen.


## Stand v57 – App-Start nach Updates, lesbares Aktivitätslog

- **Apps starten nach einem OS-Update wieder:** Beim Start einer App wurde
  bisher nur `activate` aufgerufen; vorhandene Container mit einer älteren
  Runtime-Spezifikation (z. B. vor der Shared-Service-Umstellung oder als
  Legacy-Einzelcontainer statt Service-Stack) führten dann zu
  `runtime-conflict` und „App konnte nicht starten“. Die Aktivierung gleicht
  jetzt zuerst die vorbereitete Runtime mit dem aktuellen signierten Manifest
  ab: veraltete verwaltete Container werden gestoppt/entfernt und aus dem
  aktuellen Manifest neu erstellt, während die persistenten `/apps`-Volumes
  erhalten bleiben. Auch Shared-Service-Provider werden vor der Nutzung
  abgeglichen; der Wechsel zwischen Einzelcontainer und Service-Stack wird
  automatisch migriert.
- **Aussagekräftige Startfehler:** Der Browser meldet bei
  `app-launch-failed` jetzt die konkrete Ursache (z. B. `runtime-conflict`,
  `app-endpoint-not-ready`, Timeout oder Netzwerkfehler). Der Server bereinigt
  und begrenzt den Text und speichert ihn mit dem Ereignis; die
  Aktivitätsansicht zeigt die Ursache lesbar an und die Fehlerkarte der App
  nennt die technische Ursache.
- **Aktivitätslog und App-Logs grundlegend lesbarer:**
  - Terminal-Farbcodes/Steuerzeichen werden im Journal-API und in der
    Darstellung entfernt (kein `\u001b[32m…` mehr).
  - Ein gemeinsamer Log-Parser erkennt NestJS-Logs (Immich usw.),
    JSON-/Pino-Logs und generische Level-Präfixe und trennt Level, Kontext
    (z. B. `Api:RouterExplorer`) und eigentliche Nachricht.
  - Routine-Meldungen (Route-Mappings, Modul-Initialisierung, Boot-Spam)
    werden standardmäßig ausgeblendet und mit Zähler plus Umschalter
    angeboten; Fehler und Warnungen bleiben immer sichtbar.
  - Aktivitätslog bietet getrennte Filter für Stufe, Quelle, Ausgabekanal
    (stdout/stderr) und Suche über die bereinigte Nachricht; App-Logs haben
    zusätzlich Stufen-, Quellen- und Rauschfilter.
  - Detailansicht zeigt Level, Quelle/Kontext und die vollständige bereinigte
    Nachricht; mehrzeilige Einträge werden aufklappbar dargestellt. Exporte
    enthalten strukturierte, bereinigte Felder statt roher ANSI-JSON-Dumps.


## Stand v58 – 503 beim App-Start nach Update (Netzwerk-Migration)

- **Ursache der 503 auf `/api/v1/shell/apps/.../launch`:** Die gehärtete
  App-Netzwerkprüfung verlangte ein `rumahl-apps`-Netzwerk mit
  `enable_icc=false`. Auf Geräten, die vor dieser Härtung installiert wurden,
  existierte das alte Brückennetzwerk mit Peer-Traffic weiter. Das
  Provisioning-Skript brach deshalb beim Boot ab; der Runtime-Supervisor
  bestand seine Netzwerkprüfung nicht und beendete sich – jeder App-Start
  antwortete mit 503 (`runtime-supervisor-unavailable`), unabhängig von der
  App.
- **Automatische Migration:** `rumahl-app-network.sh` migriert ein
  bestehendes unsicheres `rumahl-apps`-Netzwerk beim Start jetzt selbst:
  Nur angehängte verwaltete App-Container (`com.rumahl.managed=true`) werden
  vorher gestoppt und getrennt, danach wird das Netzwerk sicher
  (`--internal`, `enable_icc=false`) neu angelegt. Hängt ein unbekannter
  Container am Netzwerk, wird weiterhin sicher abgebrochen (fail closed).
  Systemd startet die Migration vor dem Runtime-Supervisor.
- **Images bleiben bei Runtime-Migration erhalten:** Werden veraltete
  Container beim Manifest-/Shared-Service-Abgleich ersetzt, werden die
  lokalen Images nicht mehr gelöscht. Die neuen Container werden aus den
  bereits vorhandenen Images erstellt; ein Registry-Pull oder Internetzugang
  ist dafür nicht nötig.


## Stand v59 – Fehlgeschlagene Aktionen immer im Aktivitätslog

- **Fehlgeschlagene API-Aufrufe werden jetzt serverseitig protokolliert:**
  Bisher wurden Endpunkte wie `/launch`, `/runtime`, `/streams/*` und
  `/report` nur bei Erfolg aus dem generischen Aktivitätslog ausgeblendet.
  Bei einem Fehler (z. B. HTTP 503 beim App-Start) wurde dadurch gar kein
  Ereignis geschrieben, wenn der Browser-Report nicht ankam. Jetzt wird jede
  fehlgeschlagene oder verweigerte schreibende API-Anfrage erfasst – auch auf
  diesen Routen – inklusive HTTP-Status und der konkreten Fehlerkennung bzw.
  Detailmeldung aus der Antwort (z. B.
  `runtime-supervisor-unavailable: …`).
- **App-Startfehler erscheinen direkt als „App konnte nicht starten“:** Ein
  fehlgeschlagener Aufruf von `/api/v1/shell/apps/<id>/launch` wird
  serverseitig als `app-launch-failed` mit App, Status und Ursache gespeichert.
  Damit steht der Fehler sofort in „Activitys“ und unter „Letzte Probleme“
  im Aktivitätsmanager. Ein zusätzlicher Browser-Report kurz danach wird
  dedupliziert, damit kein Doppeleintrag entsteht.
- **Lesbare Fehlermeldungen:** Allgemeine fehlgeschlagene API-Aktionen heißen
  in der Aktivität „Aktion fehlgeschlagen“ und zeigen
  „Anfrage fehlgeschlagen (HTTP-Status): Methode/Pfad · Ursache“ statt der
  nichtssagenden generischen Zeile.


## Stand v60 – App-Framing, Custom-Fehlerseite, Konsolenwarnungen

- **iframe-CSP (`frame-ancestors 'self'`) behoben:** Container-Apps wie
  Immich oder Home Assistant senden eigene CSP-Header mit
  `frame-ancestors 'self'`, was nur ihren eigenen Port erlaubt und das Einbetten
  im Shell-iframe blockiert. Der App-Proxy blendet die App-CSP jetzt aus und
  setzt `Content-Security-Policy: frame-ancestors 'self' …` mit allen
  aktuellen Shell-Hosts und Geräte-IPs (HTTP und HTTPS). Bei Adressänderungen
  werden die App-Konfigurationen ebenfalls aktualisiert.
- **Kein 403-Rauschen durch den Vorab-Check:** Der Reachability-Check vor dem
  Einhängen des iframes folgt dem Launch-Redirect jetzt mit Same-Site-Cookie
  statt ohne Credentials; zuvor landete er ohne Cookie auf `/` und erzeugte
  ein irreführendes `403 Forbidden` in der Konsole.
- **Custom-Fehlerseite statt iframe-Fehlerseite:** Lokale Proxy-/Auth-Fehler
  (403, 500, 502, 503, 504) liefern eine kleine Brückenseite, die den Fehler
  per `postMessage` an die Shell meldet. Die Shell entfernt das iframe und
  zeigt ihren eigenen Fehlerbildschirm mit verständlicher Meldung
  („Die App hat den Zugriff abgelehnt (HTTP 403).“ bzw. „… nicht erreichbar“).
  Netzwerk-/Timeout-Fehler werden schon vor dem Mounten des iframes erkannt.
- **Konsolenwarnungen entfernt:** `pointer-lock` (und
  `focus-without-user-activation`) wurden aus den iframe-`allow`-Listen
  entfernt, da sie keine gültigen Permissions-Policy-Features sind und
  „Unrecognized feature“-Warnungen erzeugten.
- **Host-Refresh-Dienst gehärtet:** `rumahl-hosts-refresh.service` besitzt
  eigene Runtime-Verzeichnisse, startet nach `rumahl-hosts.service` und hat
  ein Start-Timeout, sodass Host-Allowlist-/Adressaktualisierungen nicht mehr
  an fehlenden Verzeichnissen oder Boot-Rennen scheitern.


## Stand v61 – Nginx-Startfehler, Linux-Login auf tty1, IP im Login-Banner

- **Nginx-Startfehler in 1.0.17 behoben:** Der Refresh-Dienst
  `rumahl-hosts-refresh.service` besaß fälschlich `RuntimeDirectory=nginx
  rumahl` als Oneshot-Dienst. Nach seinem Ende entfernte systemd dadurch
  `/run/nginx` samt `rumahl-hosts.inc`, App-Konfigurationen und
  Redirect-Include, wodurch Nginx-Reloads/Starts scheiterten. Die
  Runtime-Verzeichnisse gehören weiterhin ausschließlich dem dauerhaft aktiven
  `rumahl-hosts.service`.
- **Linux-Login auf tty1 wird wieder angezeigt:** `getty.target`, das die
  konfigurierten Getty-Dienste sammelt, war nicht in den Standard-Boot-
  Transaktionen (`multi-user.target.wants`) verlinkt; dadurch startete
  `getty@tty1.service` nach der Provisionierung nie. Stage-Overlay und
  Post-Build-Skripte verlinken `getty.target` jetzt fest; `getty@tty1` startet
  nach dem Setup wie vorgesehen mit dem Linux-Anmeldebildschirm.
- **IP-Adresse im Login-Banner:** Das von `rumahl-hosts.sh` erzeugte
  `/etc/issue` zeigt jetzt zusätzlich einen expliziten Abschnitt
  `IP address:` mit allen aktuellen Geräteadressen. Ein Drop-in für
  `getty@tty1.service` wartet vor `agetty` kurz (max. 8 s) auf eine
  Netzwerkadresse und aktualisiert das Banner, damit die IP bereits am ersten
  Login-Bildschirm sichtbar ist.


## Stand v62 – App-CORP-Fehler, ViewTransition, Linux-Login, externe Power-Signale

- **`ERR_BLOCKED_BY_RESPONSE.NotSameOrigin` behoben:** Container-Apps senden
  teils `Cross-Origin-Resource-Policy: same-origin`; da die Shell auf einem
  anderen Port (Origin) läuft, blockierte Chrome das iframe trotz HTTP 200.
  Der App-Proxy blendet `Cross-Origin-Resource-Policy` jetzt zusätzlich aus.
- **ViewTransition-Fehler behoben:** Die Cross-Document-Opt-in-Regel
  `@view-transition { navigation: auto; }` in `login.css` entfiel, da die
  Ziel-Shell sie nicht opt-in hatte (`ViewTransition opt-in disabled`).
  Zusätzlich werden bei allen programmatischen View Transitions sowohl
  `transition.ready` als auch `transition.finished` abgefangen.
- **IP-Banner bleibt aktuell:** `rumahl-hosts.sh` schreibt `/etc/issue`
  direkt in das persistente `/etc`-Overlay (Fallback Bind-Mount nur bei
  schreibgeschütztem `/etc`), sodass spätere DHCP-Adressänderungen wirklich im
  Login-Banner ankommen.
- **Linux-Login auf tty1 wirklich freigegeben:** `rumahl-setup-screen.service`
  hatte `Conflicts=getty@tty1.service serial-getty@ttyS0.service`. Auch wenn
  der Setup-Screen nach der Provisionierung per Condition übersprungen wurde,
  strich systemd dadurch `getty@tty1` aus der Boot-Transaktion. Der Konflikt
  ist entfernt; die Getty-Drop-ins sperren den Login bereits selbst während
  der Einrichtung über `ConditionPathExists=/var/lib/rumahl/.provisioned`.
- **Externe Neustart-/Herunterfahr-Signale:** Neuer aktiver Dienst
  `rumahl-shutdown.service` mit `ExecStop`-Hook. Bei externem
  `systemctl reboot/poweroff/halt`, `reboot`/`shutdown`, Ctrl+Alt+Del oder
  ACPI-Power-Taste (systemd-logind ist jetzt aktiviert und auf
  `HandlePowerKey=poweroff` konfiguriert) werden Lifecycle-Status gesetzt,
  der Gateway per SIGTERM benachrichtigt (Browser wechseln auf den
  Recovery-/Shutdown-Screen), verwaltete App-Container mit Grace-Zeitraum
  gestoppt und die Anzeige kurz gehalten, bevor systemd fortfährt.


## Stand v63 – VPN-Unterstützung (Tailscale, WireGuard, OpenVPN)

- **`/dev/net/tun` im Kernel und Host:** Der Linux-Kernel aktiviert jetzt
  `CONFIG_TUN=y` (x86-64-UEFI und QEMU), und `systemd-tmpfiles` legt im
  devtmpfs ohne udev den Charakterknoten `/dev/net/tun` (Major 10, Minor 200)
  mit Modus 0666 an. Zuvor fehlte sowohl das TUN-Modul als auch der Geräteknoten,
  wodurch der Container-Start von Tailscale mit
  `error gathering device information while adding custom device "/dev/net/tun": no such file or directory`
  fehlschlug.
- **Container-VPN-Kompatibilität:** Die bereits allowlisteten Geräte
  (`/dev/net/tun`) und Capabilities (`NET_ADMIN`, `NET_RAW`) werden nun auf
  einem Host mit echtem TUN-Gerät abgebildet; Tailscale sowie andere
  TUN-basierte VPN-Apps in Containern können starten. Bestehende vorbereitete
  Container müssen dafür nicht neu installiert werden.


## Stand v64 – Hintergrund-Apps, Umgebungsvariablen, App-Details mit Top-Navigation

- **Hintergrund-Apps:** Container-Apps ohne eigenes Fenster (kein HTTP-Endpunkt,
  kein Stream, z. B. Tailscale) erscheinen nicht mehr als nicht startbare
  Kacheln auf Desktop, Launcher, Dock, Startmenü oder in der Dateisuche. Sie
  bleiben unter Einstellungen → Apps als „Hintergrund-App“ verwaltbar und
  werden in Überwachung/Selbstheilung wie andere Always-on-Dienste behandelt.
  Im Store öffnet „Verwalten“ direkt die App-Details mit Start/Stop/Neustart.
- **Konfigurierbare Umgebungsvariablen:** Jede Container-App kann pro
  Installation eigene Umgebungsvariablen erhalten. Die Werte werden
  validiert, sortiert, atomar in einer privaten Datei (`0600`) gespeichert,
  überschreiben gleichnamige Variablen aus dem signierten Paket und werden
  beim Erstellen des Containers übergeben. Änderungen erzeugen einen neuen
  Runtime-Fingerprint, sodass der Container mit den neuen Werten neu erstellt
  wird; läuft die App bereits, startet sie nach dem Speichern automatisch neu.
- **VPN-Weiterleitung:** `rumahl-network-config.sh` aktiviert beim Boot
  IPv4-/IPv6-Forwarding im Host, damit Tailscale und andere VPN-Container als
  Subnet-Router oder Exit-Node arbeiten können.
- **App-Details neu aufgebaut:** Einstellungen → Apps → Details besitzt eine
  horizontale Top-Navigation mit drei echten Seiten:
  - **Info & Steuerung:** Übersicht, Aktivierung, Startverhalten, Container-
    Steuerung (Start/Stop/Neustart), Status, Ressourcen, Verbindungen und
    Unter-Apps.
  - **Einstellungen:** Manifest-Einstellungen der App, Umgebungsvariablen,
    Berechtigungen, Netzwerkfreigaben, Arbeitsspeicher-Limit sowie in der
    erweiterten Ansicht Image-Umgebung, Speicher, App-Daten und Deinstallation.
  - **Logs:** Container-Live-/Verlaufslogs und Aktivitätslog direkt als Seite
    statt als Modal.
- **Mobile:** Die Top-Navigation ist horizontal scrollbar, die Tabellen- und
  Umgebungsvariablen-Formulare stapeln sauber, und die Inline-Logansicht
  nutzt die verfügbare Höhe ohne Dialog-Overlay.


## Stand v65 – App-Variablen im Home-Assistant-Stil, schönere App-Details

- **Typisierte App-Variablen aus dem Paket:** Manifest-Einstellungen können
  jetzt optional einem Container-Umgebungsnamen (`env`) und einem signierten
  Standardwert (`default`) zugeordnet werden. Die Werte werden gespeichert,
  beim Erstellen des Containers als Umgebung injiziert und überschreiben
  Paket-/Image-Defaults; Änderungen an Umgebungs-relevanten Einstellungen
  starten eine laufende App automatisch neu.
- **Tailscale-Standardkonfiguration:** Für `com.tailscale.server` liefert der
  OS-eigene Einstellungskatalog typisierte Optionen (Auth-Key, Gerätename,
  Tailnet-DNS, Subnetz-Routen, nur einmal anmelden, Userspace-Netzwerk,
  Zusatzargumente, lokale Metriken), solange das Paket selbst noch keine
  Einstellungen deklariert. Paket-Deklarationen haben Vorrang.
- **Home-Assistant-artige Oberfläche:** App-Variablen erscheinen als klare
  Optionszeilen mit Titel, Beschreibung, Typ-/Env-Badge und passendem Control
  (Toggle-Switch, Eingabefeld, Passwortfeld, Auswahlliste). Eigene
  Umgebungsvariablen stehen darunter als nummerierte Karten mit Hinzufügen,
  Entfernen und Prioritäts-Hinweis bereit.
- **Schönere Logs-Seite:** Segmentierte Tabs (Live/Verlauf/Aktivität),
  kompakte Toolbar, terminalartige Logzeilen mit Level-Farbkanten und
  Hover, Aktivitätskarten mit aufklappbaren Details sowie eine aufgeräumte
  Fußzeile mit Pager/Export.
- **App-Daten & Diagnose:** App-Daten mit Werkzeugleiste, Ordner-/Datei-Icons
  und lesbaren Größen; Speicher mit Fortschrittsbalken; Image-Umgebung als
  kompakte Tabelle; Arbeitsspeicher und Netzwerkfreigaben als eigene Karten.
- **Mobile:** Optionszeilen, eigene Variablen, Logs, Daten und Diagnosekarten
  stapeln sauber und bleiben ohne horizontales Überlaufen bedienbar.


## Stand v66 – Einheitliches OS-Design, vollständige App-Variablen, Installations-Recovery

- **Einheitliches rumahl-OS-Design:** App-Variablen, eigene Umgebungsvariablen,
  Logs, App-Daten, Speicher, RAM-Limit und Image-Umgebung verwenden jetzt die
  nativen Settings-Bausteine (`section-title`, `settings-group`, `setting`-
  Zeilen, `RumahlButtonGroup`, native Eingaben/Auswahl/Switches) statt eigener
  Karten, Verläufe oder Sonderflächen.
- **Logs-Seite im Settings-Design:** Native Tab-Gruppe für Live/Verlauf/
  Aktivität, Filterleiste im Settings-Kartenstil, Log- und Aktivitätslisten in
  derselben Zeilen-/Trennlinienoptik wie andere Einstellungen, native Buttons
  und Pager.
- **Geheime Felder:** Konfigurierte Secrets zeigen jetzt maskierte Punkte
  (`••••••••••••`) statt eines Hinweistexts; der Klartext bleibt weiterhin
  schreibgeschützt und wird vom Server nie zurückgegeben.
- **Vollständige App-Variablen:** Für Tailscale stehen jetzt alle wichtigen
  Optionen bereit: Accept DNS, Accept routes, Advertise as an app connector,
  Advertise as an exit node, Advertise subnet routes, Advertise tags, Exit
  node, Log suppression, Log upload, Login server, Stateful filtering,
  Source NAT for subnet routes, Userspace networking, Auth key, Device name,
  Only sign in once, Extra arguments und Local metrics. Flags werden korrekt
  zu `TS_EXTRA_ARGS`/`TS_TAILSCALED_EXTRA_ARGS` zusammengesetzt.
- **Einstellungen für weitere Apps:** Alle bekannten Store-Container-Apps
  erhalten eine Zeitzonen-Option; zusätzlich sind passende Optionen für
  Nextcloud, Nginx Proxy Manager, Ollama, Open WebUI, Paperless, Mealie,
  Linkding, Pi-hole, FreshRSS und Jellyfin hinterlegt. Paket-Deklarationen und
  eigene Umgebungsvariablen haben Vorrang.
- **Installationsfehler „app is already installed“ behoben:** Vergangene
  unvollständige Installationsvorgänge werden vor einem neuen Install/Update
  bereinigt bzw. stellvertretend kompensiert. Eine alte Journal-Operation mit
  anderer Installations-ID kann keine neue Installation mehr blockieren; nur
  die in der aktuellen Anfrage erzeugte Operation wird fortgesetzt.


## Stand v67 – Immer-aktiv-Schalter, Autostart/Restart, Logs mit RUI

- **Immer aktiv pro App:** In den App-Details unter Info & Steuerung kann
  für jede Container-App zwischen „Immer aktiv“ und bedarfsgesteuert
  gewechselt werden. Die Wahl wird pro Installation persistent gespeichert
  und überschreibt das Manifest-Startverhalten.
- **Autostart und Absturz-Neustart:** Bei „Immer aktiv“ wird der Container mit
  Restart-Policy neu erstellt und sofort gestartet. Beim Systemstart startet
  ein Abgleichdienst alle effektiven Always-on-Apps automatisch (außer im
  Safe-Mode oder bei Quarantäne); nach Abstürzen übernimmt die
  Restart-Policy von Docker. Beim Abschalten wird die App gestoppt und beim
  nächsten Bedarfsstart ohne automatische Restart-Policy erstellt.
- **Logs mit RUI-Komponenten:** Die Logs-Seite verwendet ausschließlich
  bestehende RUI-Bausteine (`GroupContainer`, `RumahlSearchField`,
  `RumahlButtonGroup`, `RumahlSelect`, `RumahlSwitch`, `Button`) statt eigener
  Eingabefelder, Filter-Buttons oder Karten. Keine neuen UI-Komponenten.
