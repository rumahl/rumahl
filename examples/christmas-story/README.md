# Winterhain — Das Licht der 24 Nächte

Die Weihnachtsgeschichte zum **Nordpol**-Theme: ein Prolog, 24 Kapitel und
sieben Figuren mit eigenen Porträts. Die Geschichte spielt in Winterhain, dem
verborgenen Dorf des Weihnachtsmanns hinter dem Nordlicht.

## Die Website

| Seite | Inhalt |
| --- | --- |
| `index.html` | Hero, Prolog, Adventskalender, Figuren-Vorschau und Dorf |
| `chapter.html?tag=1` | Leseseite eines Kapitels mit Herzfunke, Figuren und Ortskarte |
| `characters.html` | Alle sieben Figuren mit Avatar, Rolle, Zitat und Biografie |

Die Geschichte öffnet vom **1. bis 24. Dezember 2026** jeden Tag ein Kapitel.
Ab dem 25. Dezember bleiben alle 24 Kapitel dauerhaft geöffnet. Vor dem ersten
Dezember zeigt der Kalender einen Countdown.

Für die Redaktion gibt es eine Vorschau, die alle Kapitel sofort öffnet:

```text
index.html?preview=1
chapter.html?tag=1&preview=1
```

`?preview=1` bleibt beim Weiterklicken erhalten; die kleine Vorschau-Pille oben
beendet den Vorschaumodus wieder.

## Lokal öffnen

Kein Build, keine Abhängigkeiten. Im Ordner:

```sh
python3 -m http.server 8080
# http://127.0.0.1:8080/
```

Die Seiten funktionieren auch über einen beliebigen statischen Webserver. Für
die lokale Vorschau per `file://` ist ein Server empfehlenswert, weil Browser
lokale Dateien unterschiedlich streng behandeln.

## Figuren

- **Nika** — Sternenkind in Ausbildung
- **Nikolaus** — der Weihnachtsmann von Winterhain
- **Tilda** — Elfen-Erfinderin
- **Pelle** — Wichtel und Sammler
- **Donner** — Rentier und Pfadfinder
- **Hulda** — Hüterin des Schnee-Archivs
- **Der Graue Gast** — der stille Gast, der seit dem ersten Advent wartet

Die Avatare sind handgebaute SVG-Illustrationen. Der Hero ist eine eigene SVG-
Szene von Winterhain; es gibt keine externen Bilder, Schriften oder Tracker.

## Dateien

```text
index.html          Startseite mit Kalender
chapter.html        Kapitel-Leseseite
characters.html     Figurengalerie
styles.css          das gesamte Website-Design
story.js            Prolog, 24 Kapitel, Figuren und Orte als Daten
app.js              Kalenderlogik, Kapitel-Rendering, Lesefortschritt, Menü
assets/             Hero, Favicon und die sieben Figuren-Avatare
```

Der Lesefortschritt wird nur lokal im Browser gespeichert (`winterhain.read.v1`).
Es gibt keine Cookies, kein Tracking und keine Server-Kommunikation.
