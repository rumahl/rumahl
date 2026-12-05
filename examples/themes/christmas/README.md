# Nordpol — Christmas theme for rumahl OS

Ein filmreifer Weihnachtsabend am Nordpol: Polarlicht über einem verschneiten
Tannenwald, eine Kerzenhütte, fallender Schnee, eine geschmückte Tanne und
warmes Messinglicht auf jeder Fläche.

## Installation

1. `Einstellungen → Personalisierung → Designs` öffnen.
2. **Design installieren** wählen und `christmas.zip` auswählen.
3. Auf **Anwenden** tippen. Die Oberfläche lädt einmal neu.

Alternativ funktioniert auch die entpackte `theme.json`; das ZIP ist der
vollständige, portable Theme-Paketstand inklusive Vorschau.

## Die Geschichte

Zum Theme gehört eine eigenständige Adventskalender-Website im Repository:
[`examples/christmas-story`](../../christmas-story/README.md). Sie erzählt in
einem Prolog und 24 Kapiteln die Geschichte von Winterhain, dem verborgenen
Dorf hinter dem Nordlicht, und stellt sieben Figuren mit eigenen SVG-Avataren
vor. Vom 1. bis 24. Dezember öffnet sich dort jeden Tag ein Kapitel; ab
Heiligabend bleiben alle Nächte geöffnet.

Die Website ist bewusst kein Bestandteil des Theme-ZIPs: Sie wird separat als
statische Seite veröffentlicht, während das Theme weiterhin nur aus
`theme.json`, `styles.css`, `code.js` und `preview.jpg` besteht.

## Enthalten

- `theme.json` — Manifest, Farb-/Material-Tokens, 30 eigene Weihnachts-Icons
  (Schneeflocken-Zahnrad, Geschenk, Schneemann, Stern, Tannenzweig-Haus …) und
  fünf Einstellungen.
- `styles.css` — die komplette Szene (Himmel, Polarlicht, Mond, Berge, Wald,
  Hütte, Dorftanne, Schnee, Frost auf Fenstern) sowie die Weihnachtsfassung für
  Topbar, Dock, Fenster, Einstellungen, Launcher, Menüs und Store.
- `code.js` — deterministische Sterne, 54 Tannen, Schneepartikel, ein dezenter
  Sternenstaub-Zeiger, Parallaxe zwischen den Szenenebenen, ein täglicher
  Weihnachts-Countdown in der Launcher-Begrüßung, seltene Nordlicht-,
  Schneeböen- und Sternschnuppen-Momente sowie ein optionales, sehr leises
  Glockenspiel nach der ersten Interaktion. Es nutzt ausschließlich die
  Theme-SDK-Layer; keine Shell-, App-, Storage- oder Netzwerk-APIs.
- `preview.jpg` — echte Vorschau aus der Demo.

## Custom Code

`code.js` ist die Custom-Code-Schicht des Themes (vergleichbar mit Hallows),
aber vollständig auf Weihnachten ausgerichtet:

- baut deterministisch die komplette Szene aus Sternen, Tannen, Hütte, Tanne,
  Schnee und Polarlicht in den beiden Theme-Layern auf;
- bewegt die Szenenebenen leicht mit der Maus (Parallaxe) und lässt auf freiem
  Desktop/Launcher beim Klick kleine Schneepuffs entstehen;
- berechnet den täglichen Weihnachts-Countdown und reagiert live auf einen
  Sprachwechsel (`<html lang>`);
- inszeniert alle 34–92 Sekunden ein seltenes Wunder: ein helleres Polarlicht,
  eine Schneeböe oder eine Sternschnuppe mit langem Goldschweif;
- spielt dazu optional ein sehr leises, dreistimmiges Glockenspiel, aber erst
  nach der ersten Nutzerinteraktion (Autoplay-Regel der Browser);
- räumt beim Theme-Wechsel alle Timer, Listener, Audio- und DOM-Ressourcen auf.

## Theme-Einstellungen

| Einstellung | Wirkung |
| --- | --- |
| Schneefall | Anzahl der Schneeflocken, 0–100 |
| Fensterfrost | Stärke des Frosts an den Fensterecken |
| Polarlicht | animierte Nordlichtbänder ein-/ausschalten |
| Lichterkette | Glühbirnen an Dock und Dorftanne ein-/ausschalten |
| Sternenstaub | goldene Sternspur am Zeiger und Schneepuffs beim Klick |
| Glocken | leises Glockenspiel bei seltenen Sternschnuppen, erst nach der ersten Interaktion |

Alle Bewegungen und die seltenen Ereignisse folgen der Systemeinstellung:
`Animationen aus`, `Reduzierte Bewegung` und der Performance-Modus stoppen sie.
Die statische Szene und der Countdown bleiben sichtbar.

Der Countdown richtet sich nach `document.documentElement.lang`: auf Deutsch
erscheint `NOCH 31 TAGE BIS WEIHNACHTEN` / `FROHE WEIHNACHTEN`, auf Englisch
`31 DAYS UNTIL CHRISTMAS` / `MERRY CHRISTMAS`.

## Neu bauen

```sh
python3 scripts/package-theme.py examples/themes/christmas examples/themes/christmas.zip
```
