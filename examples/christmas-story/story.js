/* Winterhain — Das Licht der 24 Nächte
 * Story data for the advent calendar website. Plain data only; the page scripts
 * render it without innerHTML so every line stays text.
 */
window.WINTERHAIN_STORY = {
  title: "Winterhain",
  subtitle: "Das Licht der 24 Nächte",
  tagline: "Eine Weihnachtsgeschichte in 24 Kapiteln",
  setting:
    "Hinter dem Nordlicht liegt ein Dorf, das auf keiner Karte steht. Hier werden die Gaben für die Welt vorbereitet – und jedes Jahr im Dezember wird ein Stern entzündet, der aus den kleinen Momenten der Menschen gemacht ist.",

  prologue: {
    eyebrow: "Prolog",
    title: "Das Dorf hinter dem Nordlicht",
    paragraphs: [
      `Es gibt Orte, die stehen auf keiner Karte. Sie liegen nicht hinter dem letzten Berg und nicht am Ende des letzten Weges, sondern dort, wo das Nordlicht im Dezember einen Vorhang aus Grün und Gold aufzieht. Wer genau hinsieht, erkennt dahinter ein Tal. Und wer noch genauer hinsieht, erkennt Rauch, der aus kleinen Schornsteinen steigt, und Fenster, die warm wie Bernsteine leuchten.`,
      `Das Tal heißt Winterhain. Hier wohnt der Weihnachtsmann, den alle nur Nikolaus nennen. Hier arbeiten die Wichtel, die Elfen und ein paar sehr geduldige Rentiere. In der Werkstatt am Sternenbach werden Holzpferde geschnitzt, Sterne aus Zinn gegossen und Briefe gelesen, die mit Bleistift, Buntstift oder zitternder Hand geschrieben wurden. Und über allem, auf dem höchsten Turm, steht der Herzstern.`,
      `Der Herzstern ist kein gewöhnlicher Stern. Er leuchtet nicht von selbst. Jedes Jahr, zwischen dem ersten und dem vierundzwanzigsten Dezember, sammeln die Bewohner von Winterhain vierundzwanzig Herzfunken. Einen für jede Nacht. Es sind keine funkelnden Steine, sondern kleine, unscheinbare Dinge: ein geteiltes Brot, ein zugehörtes Schweigen, ein Mut, der weitergereicht wird. In der Heiligabendnacht legen sie die Funken in den Stern, und das Licht, das dann über Winterhain aufgeht, findet den Weg in jedes Kinderzimmer der Welt.`,
      `Doch in diesem Jahr geschah etwas, das es noch nie gegeben hatte. Der Herzstern erwachte zu früh – und erlosch. Schon Ende November wurde sein Licht grau, und die Zeitglocke auf dem Marktplatz blieb um eine Minute vor Mitternacht stehen. Nikolaus stand lange vor dem Turm, die Hände in den Taschen seines grünen Mantels, und sagte kein Wort.`,
      `Nur Nika, das Mädchen mit der roten Mütze, sah in dieser Nacht noch etwas anderes. Am Rand des Tannenthals, dort, wo der Schnee in den Wald übergeht, stand eine Gestalt. Sie war grau wie Atem in der Kälte, und ihre Augen waren zwei kleine, ruhige Lichter. Als Nika blinzelte, war die Gestalt verschwunden. Aber auf der Fensterbank lag eine Spur aus Frost, die aussah, als hätte jemand mit den Fingern nach der Wärme getastet.`,
      `Vielleicht beginnt jede Weihnachtsgeschichte mit einem Licht, das zu früh erlischt. Und mit jemandem, der nicht wegschaut.`
    ]
  },

  characters: [
    {
      id: "nika",
      name: "Nika",
      role: "Sternenkind in Ausbildung",
      age: "12 Jahre",
      avatar: "assets/characters/nika.svg",
      color: "#ff6b6b",
      quote: "Vielleicht muss ein Licht nicht groß sein. Es muss nur jemandem gehören.",
      bio: "Nika lebt seit drei Wintern in Winterhain und trägt die rote Mütze ihrer Großmutter, die früher selbst den Herzstern gehütet hat. Sie putzt Laternen, sortiert Sternsplitter und stellt zu viele Fragen. Vor der Dunkelheit hat sie Angst. Vor dem Wegschauen noch mehr.",
      traits: ["neugierig", "stur", "warmherzig", "fürchtet die Dunkelheit"],
      first: "Prolog"
    },
    {
      id: "nikolaus",
      name: "Nikolaus",
      role: "Der Weihnachtsmann von Winterhain",
      age: "so alt wie die Geschichten reichen",
      avatar: "assets/characters/nikolaus.svg",
      color: "#f3c969",
      quote: "Geschenke kann man zählen. Zeit nicht.",
      bio: "Nikolaus ist groß, leise und ein besserer Zuhörer, als er selbst glaubt. In seiner Werkstatt hängen hundert Listen, aber auf keiner steht, wann er zuletzt mit jemandem am Feuer gesessen hat. In diesem Jahr ist er müder als sonst – und das ist das erste Geheimnis, das er nicht in eine Schublade stecken kann.",
      traits: ["geduldig", "gütig", "erschöpft", "liebt Holzarbeit"],
      first: "Prolog"
    },
    {
      id: "tilda",
      name: "Tilda",
      role: "Elfen-Erfinderin",
      age: "96 Elfenjahre",
      avatar: "assets/characters/tilda.svg",
      color: "#8de3c0",
      quote: "Wenn es nicht funktioniert, ist es noch nicht fertig.",
      bio: "Tilda baut Messgeräte, die niemand bestellt hat, und repariert Dinge, von denen alle behaupten, sie seien kaputt. Ihre Werkbank ist ein ruhiger Ort, bis sie den richtigen Hebel findet. Sie rechnet mit allem – nur nicht damit, dass man einen Stern nicht mit Zahnrädern fangen kann.",
      traits: ["klug", "schlagfertig", "erfindungsreich", "ungeduldig"],
      first: "Kapitel 1"
    },
    {
      id: "pelle",
      name: "Pelle",
      role: "Wichtel und Sammler",
      age: "11 Wichteljahre",
      avatar: "assets/characters/pelle.svg",
      color: "#ffcf9e",
      quote: "Verlorene Dinge sind nur Dinge, die noch jemand sucht.",
      bio: "Pelle hat eine Tasche voller Knöpfe, Schnürsenkel, Kronkorken und einer besonders wichtigen Murmel. Er behauptet, jeder Fund erzähle, wem er gehört. Niemand weiß, ob das stimmt. Aber wenn Pelle lacht, werden die Flure der Werkstatt heller.",
      traits: ["fröhlich", "frech", "treu", "findet immer etwas"],
      first: "Kapitel 1"
    },
    {
      id: "donner",
      name: "Donner",
      role: "Rentier und Pfadfinder",
      age: "9 Rentierjahre",
      avatar: "assets/characters/donner.svg",
      color: "#c9a36a",
      quote: "Ich sehe nicht die Nacht. Ich sehe die Wege darin.",
      bio: "Donner ist der Einzige im Tal, der die Nachtpfade findet, wenn der Schnee fällt. Seine Geweihe glimmen, sobald ein Herzfunke in der Nähe ist. Nach einem Sturm vor zwei Jahren geht er nicht mehr gern allein durch den Wald. Vielleicht wartet er nur darauf, dass jemand ihm Gesellschaft leistet.",
      traits: ["sanft", "mutig", "schreckhaft", "orientsicher"],
      first: "Kapitel 4"
    },
    {
      id: "hulda",
      name: "Hulda",
      role: "Hüterin des Schnee-Archivs",
      age: "die Älteste von Winterhain",
      avatar: "assets/characters/hulda.svg",
      color: "#a9d9ff",
      quote: "Geschichten sind der kürzeste Weg zwischen zwei Herzen.",
      bio: "Hulda wohnt unter einem Hügel, umgeben von Büchern, die aus Schnee und Stimmen gemacht sind. Sie erinnert sich an jede Geschichte, die je in Winterhain erzählt wurde. Und an eine, die noch niemand gehört hat. Sie wartet geduldig darauf, dass jemand fragt.",
      traits: ["weise", "geduldig", "neugierig", "kennt jede Geschichte"],
      first: "Kapitel 6"
    },
    {
      id: "stille",
      name: "Der Graue Gast",
      role: "Der stille Gast",
      age: "unbekannt",
      avatar: "assets/characters/grauer-gast.svg",
      color: "#c7d3dc",
      quote: "Ich wollte nicht das Licht nehmen. Ich wollte nur nicht allein sein.",
      bio: "In diesem Jahr hat ihn niemand eingeladen. Er steht am Rand des Dorfes, wo der Schnee in den Wald übergeht, und wartet. Er ist nicht böse. Er ist nur sehr leise. Wer ihn ansieht, bemerkt zwei kleine Lichter, die auf einen Platz am Feuer warten. Erscheint ab Kapitel 7.",
      traits: ["stumm", "einsam", "sanft", "aus Nebel und Schnee"],
      first: "Kapitel 7"
    }
  ],

  locations: [
    {
      id: "aurora-tor",
      name: "Das Aurora-Tor",
      description:
        "Ein Vorhang aus Grün und Gold, der sich nur im Dezember öffnet. Wer ihn durchquert, hört für einen Moment die eigene Lieblingsmelodie.",
      icon: "M3 20V9l9-6 9 6v11M7 20v-7h10v7"
    },
    {
      id: "winterhain",
      name: "Winterhain",
      description:
        "Das verborgene Dorf im Tal. Werkstätten, Backhäuser, ein Marktplatz und mehr Schornsteine, als man in einer Nacht zählen kann.",
      icon: "M3 11.5 12 3l9 8.5M5 10v11h14V10M9 21v-6h6v6"
    },
    {
      id: "herzstern-turm",
      name: "Der Herzstern-Turm",
      description:
        "Der höchste Punkt von Winterhain. Oben wacht der Herzstern. Wenn sein Licht brennt, werden die längsten Nächte ein wenig kürzer.",
      icon: "M9 21V7l3-4 3 4v14M5 21h14M12 3V1M8 7h8"
    },
    {
      id: "werkstatt",
      name: "Die Werkstatt am Sternenbach",
      description:
        "Hier wird gesägt, gemalt, genäht und geflucht. Zwischen Hobelspänen und Sternenstaub entstehen die Gaben für die Nacht.",
      icon: "M4 20 20 4M14 4l6 6M3 17l4 4M7.5 13.5l3 3"
    },
    {
      id: "archiv",
      name: "Das Schnee-Archiv",
      description:
        "Huldas Bibliothek unter dem Hügel. Die Bücher bestehen aus gefrorenen Stimmen, und manche Seiten tauen erst auf, wenn man die richtige Frage stellt.",
      icon: "M4 5h6a2 2 0 0 1 2 2v14a3 3 0 0 0-3-3H4zM20 5h-6a2 2 0 0 0-2 2v14a3 3 0 0 1 3-3h5z"
    },
    {
      id: "rentierlichtung",
      name: "Die Rentierlichtung",
      description:
        "Eine offene Schneefläche am Waldrand. Hier üben die jungen Rentiere das Fliegen und die alten das Warten. Nicht jeder Weg ist sichtbar.",
      icon: "M12 21V9M8 3l1 5 3 1 3-1 1-5M6 8l3 3M18 8l-3 3M9 15l3 2 3-2"
    },
    {
      id: "tannenthal",
      name: "Das Tannenthal",
      description:
        "Ein Wald, der zuhört. Die Bäume flüstern Erinnerungen, und wer zu laut spricht, bekommt eine Ladung Schnee auf die Mütze.",
      icon: "M12 3 5 12h3l-2 5h12l-2-5h3zM12 17v4"
    }
  ],

  chapters: [
    {
      day: 1,
      title: "Das Tor im Nordlicht",
      teaser: "Auf dem höchsten Turm von Winterhain erlischt ein Stern. Nika hört auf ein Licht, das noch da ist.",
      location: "Der Herzstern-Turm",
      characters: ["nika", "nikolaus"],
      spark: "Zuhören",
      paragraphs: [
        `Am ersten Dezember stand Nika auf dem obersten Gerüst des Herzstern-Turms und polierte einen Stern, der nicht mehr glänzte. Der Wind trug kleine Eiskristalle an ihre Wangen, und ihre Handschuhe waren viel zu dünn. Unter ihr lag Winterhain im Schnee: die Werkstatt mit dem schiefen Schornstein, der Marktplatz mit der stehengebliebenen Zeitglocke, die Hütten, in denen schon die ersten Adventskerzen flackerten. Alles war so, wie es sein sollte. Nur der Stern über ihr war grau.`,
        `Nika legte die Hand auf seine kalte Kante. In ihrer Kindheit hatte sie geglaubt, der Herzstern sauge das Licht aus dem Himmel. Jetzt wusste sie, dass er es aus den Menschen nahm – aus kleinen, warmen Momenten, die niemand aufschrieb. Vielleicht war er deshalb müde. Vielleicht hatte in letzter Zeit niemand mehr einen Moment liegen lassen.`,
        `„Nika!“, rief eine Stimme von unten. Nikolaus stand im Hof, den grünen Mantel bis zum Kinn geschlossen, und sah aus, als hätte er die ganze Nacht nicht geschlafen. „Komm herunter. Wir müssen reden.“`,
        `In der Werkstatt brannten drei Öllampen. Tilda war da, die Elfe mit den Kupferhaaren, und Pelle, der mit den Füßen baumelte, weil die Stühle in der Werkstatt für seine Beine gemacht waren. Nikolaus öffnete eine kleine Schachtel aus dunklem Holz. Sie war leer bis auf eine Spur aus goldenem Staub. „Die Herzfunken“, sagte er leise. „In diesem Jahr sind sie verschwunden.“`,
        `Niemand widersprach. Draußen ging ein Wind durch die Gassen. Nika dachte an die graue Gestalt im Wald und an den Frost auf der Fensterbank. Sie hätte es sagen können. Aber sie wollte zuerst verstehen, was Nikolaus so müde machte.`,
        `„Ich weiß nicht, wie es passiert ist“, sagte Nikolaus. „Vielleicht habe ich zu viel getan. Vielleicht habe ich nicht genug zugehört.“ Es war das erste Mal, dass Nika ihn so sprechen hörte. Etwas in ihrer Brust wurde schwer und warm zugleich.`,
        `Ein winziger Punkt aus Licht löste sich von ihrer Handfläche und sank in die kleine Holzkiste. Er flackerte, als wolle er lachen. Nika sah nach, ob Tilda es bemerkt hatte, und flüsterte: „Ich höre zu.“ Der Punkt blieb.`
      ]
    },
    {
      day: 2,
      title: "Die stehengebliebene Uhr",
      teaser: "Die Zeitglocke hängt bei 23:59 fest. Nikolaus gesteht sich ein, dass auch er Hilfe braucht.",
      location: "Der Marktplatz",
      characters: ["nika", "nikolaus", "tilda", "pelle"],
      spark: "Ehrlichkeit",
      paragraphs: [
        `Der Marktplatz von Winterhain war um diese Uhrzeit normalerweise voller Stimmen. Jetzt standen nur die Glocke und ein paar dicke Krähen im Schnee. Die Zeitglocke zeigte 23:59, und der Pendel rührte sich nicht. Nika legte ein Ohr an das schwarze Eisen. Nichts. Nicht einmal die feine Stimme der Zahnräder.`,
        `Pelle war schon zweimal um den Glockenturm gerannt, um zu sehen, ob das Warten dadurch schneller ging. Tilda hatte den Klöppel geöffnet, ein Zahnrad ausgebaut und gegen den Turm geklopft. „Es ist nicht kaputt“, sagte sie. „Es wartet. Aber ich weiß nicht, worauf.“`,
        `Nikolaus kam über den Platz, in jeder Hand einen Eimer Wasser. Er wollte die Treppe hoch, um selbst nachzusehen, obwohl seine Hände rot von der Kälte waren. Nika nahm ihm den schwereren Eimer ab. „Du musst nicht alles allein tragen“, sagte sie.`,
        `Nikolaus sah sie an, als hätte sie eine Sprache gesprochen, die er verlernt hatte. Dann setzte er sich auf die Treppenstufe und erzählte ihnen, dass er in diesem Jahr jeden Brief dreimal gelesen hatte. Dass er jede Nacht glaubte, noch eine Liste fertigstellen zu müssen. Dass er vergessen hatte, wann er zuletzt in der Schneegrube gelacht hatte.`,
        `„Ich habe die Uhr nicht aufgezogen“, sagte er. „Nicht, weil ich es vergessen habe. Sondern weil ich wollte, dass die Zeit stehen bleibt.“ Die Wahrheit war so groß, dass sie kaum in den stillen Platz passte. Pelle hörte auf zu baumeln. Tilda ließ den Schraubenschlüssel sinken.`,
        `In der kleinen Holzkiste glomm ein zweiter Funke auf. Er war nicht hell, aber warm wie ein Handschuh an einem kalten Morgen. Nika hielt die Kiste an ihre Brust.`,
        `Bevor sie ging, legte Nikolaus seine Hand auf den Glockenstrick und sagte: „Ich brauche Hilfe.“ Die Uhr bewegte sich nicht. Aber der Zeiger zitterte.`
      ]
    },
    {
      day: 3,
      title: "Die Werkstatt der kleinen Lichter",
      teaser: "Tilda baut ein Messgerät für Dinge, die sich nicht messen lassen. Der dritte Funke entsteht beim Reparieren.",
      location: "Die Werkstatt am Sternenbach",
      characters: ["nika", "tilda"],
      spark: "Zuhören, wenn es weh tut",
      paragraphs: [
        `Tildas Werkstatt war ein Ort, an dem selbst die Luft nach Zinn und warmem Öl roch. An der Wand hingen Zangen, Bohrer, eine Laubsäge und ein selbstgebautes Karussell, das niemand benutzte. In der Mitte stand ein Gerät mit mehr Rädchen, als Nika zählen konnte. „Das ist mein Lichtmesser“, erklärte Tilda. „Es kann einen Funken sehen, bevor er entsteht.“`,
        `„Und warum funktioniert es nicht?“ Nika drehte langsam am östlichen Rädchen. Sofort sprang die Nadel auf. Tilda sah sie an. „Ich habe vergessen, den Faden zu ziehen.“ Sie klang beinahe verlegen.`,
        `Gemeinsam fanden sie den Fehler: eine winzige Feder in der Laterne, die Nika am Gürtel trug. Tilda legte sie in das Gerät, und zum ersten Mal an diesem Morgen zeigte der Lichtmesser etwas an. Ein schwaches Zittern, kaum mehr als ein Atemzug. Der Herzstern über dem Dorf war noch nicht tot.`,
        `Nika fiel ein Stein vom Herzen, und gleichzeitig wurde ihr schlecht. Wenn der Stern noch lebte, dann konnte er jetzt erlöschen. Tilda schraubte weiter, ohne aufzusehen. „Ich habe dir etwas nicht erzählt“, sagte sie. „Ich habe Angst, dass das hier nichts ändert. Ich baue nur kleine Dinge. Einen Stern repariert man nicht mit einem Schraubenschlüssel.“`,
        `Nika sah die unzähligen Werkzeuge an. Jedes war einmal ein kleiner, nutzloser Gedanke gewesen, der es bis in die Werkstatt geschafft hatte. „Vielleicht ist das der Punkt“, sagte sie. „Man repariert ihn nicht auf einmal.“`,
        `Tilda lachte, kurz und trocken. Dann zog sie eine Schublade auf und holte einen kleinen Zinnstern hervor, der schief in der Mitte saß. „Das war mein erster. Meine Mutter sagte, man kann von unten sehen, dass er noch fehlt.“ Sie stellte ihn auf die Werkbank.`,
        `In der Holzkiste rollte der dritte Funke heran. Er war voller Werkzeugspuren, und er leuchtete fester als die anderen.`
      ]
    },
    {
      day: 4,
      title: "Der Rentierpfad",
      teaser: "Donner findet Wege in der Nacht. Aber heute braucht er Nika, um den ersten Schritt zu tun.",
      location: "Die Rentierlichtung",
      characters: ["nika", "donner"],
      spark: "Vertrauen",
      paragraphs: [
        `Die Rentierlichtung lag still unter einer Decke aus Schnee. Ein altes Rentier stand zwischen den Futterkrippen, den Kopf gesenkt, die Geweihe wie eine Krone aus dunklem Holz. Donner war der ruhigste Bewohner von Winterhain. Man hörte ihn, wenn er über den Hof ging, und manchmal hörte man ihn auch danach noch.`,
        `„Nikolaus sagt, du findest Wege, die ich nicht sehe“, begann Nika. Donner schnaubte. „Nikolaus sagt viel, wenn er müde ist.“ Sie setzte sich in den Schnee, ohne auf eine Einladung zu warten. „Ich fürchte mich im Dunkeln“, sagte sie. „Es tut mir leid. Ich wollte nicht, dass du es so früh erfährst.“`,
        `Donner sah sie lange an. Dann senkte er den Kopf so tief, dass seine Nase fast den Schnee berührte. „Vor zwei Jahren hat mich ein Sturm in den Wald getrieben. Seitdem sehe ich die Pfade. Aber ich gehe sie nicht mehr allein.“`, 
        `Sie schwiegen so lange, dass der Schnee auf Nikas Mütze liegen blieb. Schließlich stand Donner auf, schüttelte sich und tat den ersten Schritt in Richtung des Tannenthals. Seine Geweihe begannen zu glimmen, warm und golden wie Fensterlicht.`,
        `Nika hielt ihm die Kiste der Herzfunken hin. „Ich kann die Funken nicht allein tragen“, sagte sie. „Kannst du mitkommen?“ Donner schnaubte, diesmal wie ein Lachen. „Ich kann langsam gehen. Schnell fliegen kann ich später.“`,
        `Als sie die Lichtung verließen, schwebte ein vierter Funke aus dem Schnee. Er war weiß und hatte die Form eines kleinen Hufabdrucks.`
      ]
    },
    {
      day: 5,
      title: "Zimt und Zauber",
      teaser: "Auf dem Markt findet Nika ein Rezept, das keine Zutaten braucht. Nur eine Geschichte.",
      location: "Der Zimtmarkt",
      characters: ["nika", "pelle", "tilda"],
      spark: "Erinnerung",
      paragraphs: [
        `Der Zimtmarkt roch nach gebrannten Mandeln, Wachs und dem besonderen Winterhainer Gewürz, von dem Tilda behauptete, es sei nur Zimt mit viel Selbstvertrauen. Pelle war schon drei Stände weiter und verhandelte mit einer Händlerin über einen Knopf, der angeblich Glück brachte. Nika blieb bei Frau Maren stehen, die Lebkuchensterne verkaufte, die aussahen wie kleine, braune Sonnen.`,
        `„Du bist die neue Sternwärterin“, sagte Frau Maren. „Dann brauchst du das Rezept.“ Sie schob ein vergilbtes Kärtchen über den Tresen. Nur der erste Satz war lesbar: „Nimm so viel Zeit, wie du hast.“ Danach war die Tinte ausgelaufen.`,
        `Nika drehte das Kärtchen um. Auf der Rückseite stand ein Name. Sie kannte ihn nicht. „Das ist meine Schwester“, sagte Frau Maren, als Nika fragte. „Sie hat die Sterne nach ihrer Pilgerreise gebacken. Sie sagte, sie hätten geschmeckt wie der erste Schnee auf einer warmen Hand.“`,
        `„Wo ist sie jetzt?“ Die Händlerin zuckte mit den Schultern. Sie hatte sie seit Jahren nicht gesehen. Nika blieb. Sie hörte zu, wie Frau Maren erzählte, dass sie damals gestritten hatten, dass sie nicht wusste, wie man sich wieder annähert, dass sie jeden Dezember einen zusätzlichen Stern auf das Blech legte, für den Fall, dass ihre Schwester zurückkam.`,
        `Pelle kam mit dem Knopf in der Hand zurück. Tilda hielt dicke Zimtstangen, die sie als Hebelersatz eingekauft hatte. Nika legte den Lebkuchenstern zurück in die Auslage und sagte: „Ich glaube, das Rezept ist nicht verloren.“ Sie schrieb den Namen der Schwester in ihr kleines Notizbuch.`,
        `Der fünfte Funke legte sich wie ein warmer Krümel in die Kiste. Er roch nach Zimt und ein bisschen nach Regen.`
      ]
    },
    {
      day: 6,
      title: "Das Flüstern im Tannenthal",
      teaser: "Die Bäume erzählen von einem ersten Gast, der im Winter kam. Hulda öffnet ein Buch, das noch nie aufgetaut ist.",
      location: "Das Tannenthal",
      characters: ["nika", "pelle", "hulda"],
      spark: "Stille",
      paragraphs: [
        `Das Tannenthal begann hinter der letzten Hütte, wo der Weg so schmal wurde, dass Pelle und Nika hintereinander gehen mussten. Die Bäume standen so dicht, dass der Schnee nicht bis zum Boden fiel. Es war still. Nicht die Stille eines leeren Raums, sondern die Stille von jemandem, der etwas sagen will und nicht weiß, wie.`,
        `Nika hörte zuerst nichts. Dann hörte sie ihren Namen, so leise, als käme er aus einer anderen Jahreszeit. Pelle blieb stehen und hielt die Luft an. Tilda hatte einmal gesagt, in diesem Wald wohnten die Erinnerungen. Nika hatte es für eine besonders poetische Art gehalten, sich vor dem Förster zu fürchten.`,
        `Unter der alten Fichte, die aussah wie ein schlafender Riese, saß Hulda auf einem umgedrehten Baumstumpf. Vor ihr lag ein Buch, größer als Nikas Brustkorb. Die Seiten waren aus Frost. „Ihr seid spät“, sagte sie, ohne aufzusehen. „Die Bäume flüstern seit dem ersten Advent von einem, der draußen steht.“`,
        `„Ich habe es gesehen“, sagte Nika. Sie erzählte von der grauen Gestalt. Hulda blätterte in dem Buch. Sie sagte nichts, aber ihre Hände zitterten. „Hier steht, dass die erste Herzstern-Nacht nicht mit einem Geschenk begann. Sie begann mit einem Gast, der auf die Wärme wartete. Und niemand fragte nach seinem Namen.“`,
        `Pelle setzte sich auf die Wurzeln. „Was ist mit ihm passiert?“ Hulda schloss das Buch. „Das weiß niemand. Die Seite ist gefroren.“ Das Flüstern der Bäume wurde leiser. Nika legte die Hand auf die Rinde der Fichte. Sie dachte nicht an ein Rätsel, das sie lösen wollte. Sie dachte an jemanden, der nicht wusste, ob er klopfen durfte.`,
        `In der Kiste erschien der sechste Funke. Er glitzerte nicht. Er war einfach da, wie Stille nach einem langen Gespräch.`
      ]
    },
    {
      day: 7,
      title: "Der Schatten am Fenster",
      teaser: "Nika lässt ein Licht auf der Fensterbank. Am Morgen liegt ein frostiger Handabdruck daneben.",
      location: "Winterhain",
      characters: ["nika", "nikolaus", "stille"],
      spark: "Mut, nicht wegzuschauen",
      paragraphs: [
        `In der Nacht vom siebten Dezember blieb Nika lange wach. Sie saß an ihrem Fenster, die rote Mütze bis über die Ohren gezogen, und sah in den Wald. Zwischen den Bäumen stand wieder die Gestalt. Diesmal war sie näher. Ein Umriss aus Nebel, dünn wie ein Schatten, aber sie bewegte sich nicht.`,
        `Im Haus wurde es still. Nika hörte nur den Ofen und ihren eigenen Atem. Sie dachte an Nikolaus, der gesagt hatte, sie solle nicht hinausgehen. Sie dachte an Tildas Lichtmesser, das nur auf Herzfunken ansprach. Vielleicht war der Gast kein Grund zur Angst. Vielleicht war er der Grund, warum der Stern müde wurde.`,
        `Sie stand auf, nahm eine Laterne und stellte sie auf die äußere Fensterbank. Nicht als Falle. Auch nicht als Einladung. Einfach als Licht. „Ich weiß nicht, wer du bist“, flüsterte sie in die Scheibe. „Aber du musst da draußen nicht stehen.“`,
        `Die Gestalt bewegte sich. Nika blieb stehen, bis ihr die Knie wehtaten. Sie sah zu, wie der Nebel auf die Laterne zuging, ohne den Schnee zu bewegen. Eine Hand aus Frost als Abdruck auf dem Glas. Für einen Atemzug wurde die Flamme blau, dann wieder golden.`,
        `Am Morgen war der Gast verschwunden. Nur der Handabdruck war noch da, und ein siebter Funke lag in der Kiste. Er war blau wie der erste Lichtschein nach einer langen Nacht.`,
        `Nika erzählte Nikolaus nichts. Aber den ganzen Tag überließ sie die Fensterbank dem Licht.`
      ]
    },
    {
      day: 8,
      title: "Die Bibliothek unter dem Schnee",
      teaser: "Hulda zeigt ihnen das älteste Buch von Winterhain – und die eine Seite, die fehlt.",
      location: "Das Schnee-Archiv",
      characters: ["nika", "tilda", "hulda"],
      spark: "Erinnern",
      paragraphs: [
        `Das Schnee-Archiv lag unter dem Hügel, an dessen Flanke die ältesten Tannen von Winterhain standen. Man betrat es durch eine Tür, die nur ein Schatten zu sein schien, bis Hulda den Schlüssel aus einem Knoten in ihrem Haar zog. Innen war es wärmer, als der Schnee draußen vermuten ließ. Regalwände aus Eis glühten in der Farbe alter Briefe.`,
        `„Das erste Buch von Winterhain“, sagte Hulda und legte es auf den Tisch. Es war so dick, dass Tilda zwei Kerzen brauchte, um die erste Seite zu beleuchten. Nika las: „Als das Tal noch ohne Namen war, kam ein Gast durch die Nacht. Er trug die Stille mit sich. Wir hatten Angst vor ihm. Dann setzten wir ihn an unser Feuer. Am Morgen war das Nordlicht zum ersten Mal erschienen.“`,
        `Auf der nächsten Seite fehlte ein Stück. Jemand hatte es herausgeschnitten. Man sah nur noch den Anfang eines Satzes: „Der Gast, der nicht gehen wollte, heißt ...“ Danach war das Buch leer.`,
        `„Hat ihn jemand vertrieben?“ Tilda strich mit dem Finger über die Schnittkante. Hulda schüttelte den Kopf. „Ich glaube, wir haben ihn einfach vergessen. Jedes Jahr wurde das Dorf größer. Es gab mehr zu tun. Und irgendwann haben wir nicht mehr nach ihm gesehen.“`,
        `Nika dachte an die Laterne auf der Fensterbank, an den Handabdruck, an die Augen aus zwei kleinen Lichtern. Der achte Funke war nicht laut. Er war warm und schwer wie ein Geheimnis, das man lange nicht ausgesprochen hatte.`,
        `Als sie gehen wollten, sah Nika noch ein Buch, das unter einem Stapel lag. Auf dem Rücken stand in goldenen Buchstaben: „Die Kunst, einen Gast zu fragen.“ Hulda zog es hastig hervor und legte es sich auf den Schoß. „Später“, sagte sie. „Erst müssen wir verstehen, wen wir eingeladen haben.“`
      ]
    },
    {
      day: 9,
      title: "Ein Knopf für den Mut",
      teaser: "Vor der dunklen Treppe im Turm bekommt Nika etwas, das Pelle seit Jahren aufhebt.",
      location: "Der Herzstern-Turm",
      characters: ["nika", "pelle"],
      spark: "Geteilte Courage",
      paragraphs: [
        `Die Treppe unter dem Herzstern-Turm war berühmt für zwei Dinge: Sie war die längste von Winterhain, und sie hatte an jedem Absatz einen Schatten, der zu einem zu gehören schien. Nika hatte sie einmal bis zur Hälfte erklommen und war dann zurückgelaufen, ohne je jemandem zu sagen, warum.`,
        `Pelle stand am Eingang, die Mütze schief, die Tasche so voll, dass ein Schnürsenkel heraushing. „Ich hab was für dich.“ Er wühlte in den Taschen. Knöpfe, ein Kronkorken, eine Feder, ein Stück Zuckerstange. Schließlich hielt er einen kleinen, grünen Knopf in die Höhe. „Der hat mir geholfen, als ich neu im Dorf war. Der erste Tag war schlimm. Ich habe mich in der Werkstatt versteckt. Dann habe ich diesen Knopf im Schnee gefunden. Ich habe gedacht, jemand hat ihn für mich verloren.“`,
        `Nika nahm den Knopf. Er war warm, weil Pelle ihn die ganze Zeit in der Faust gehalten hatte. „Ich kann nicht zurückgeben, was du mir gibst“, sagte sie. Pelle grinste. „Dann gibst du weiter, wenn du jemanden triffst, der ihn braucht.“`,
        `Sie stiegen zusammen die Treppe hinauf. Pelle redete ohne Pause. Nika hörte zu. Auf dem dritten Absatz wurde es so dunkel, dass sie den Knopf in ihrer Hand nicht mehr sehen konnte. Sie hielt ihn fest und stieg weiter.`,
        `Hinter der letzten Biegung brannte ein winziges Licht. Es war kein Funke aus Gold, sondern blau und still, als hätte jemand lange in der Dunkelheit gewartet. Der neunte Funke lag auf der Treppenstufe.`
      ]
    },
    {
      day: 10,
      title: "Die Glocke, die nicht läutete",
      teaser: "Das ganze Dorf bringt kleine Geräusche. Zusammen reicht es für eine halbe Minute.",
      location: "Der Marktplatz",
      characters: ["nika", "nikolaus", "tilda", "pelle", "hulda"],
      spark: "Gemeinschaft",
      paragraphs: [
        `Am zehnten Dezember versammelte Nikolaus das ganze Dorf auf dem Marktplatz. Die Zeitglocke hing über ihnen wie ein großer, schwarzer Mond. „Wir werden sie gemeinsam wecken“, sagte er. „Jeder bringt etwas, das klingt.“`,
        `Pelle brachte zwei Suppenlöffel. Tilda hielt einen Schraubenschlüssel, mit dem sie auf den Laternenpfahl schlug. Die Bäckerin klopfte an ihr Blech. Hulda hatte eine kleine, silberne Glocke, die sie noch nie benutzt hatte. Nika hielt die rote Laterne ihrer Großmutter in den Händen.`,
        `Sie begannen langsam. Erst ein Klopfen, dann ein Klingen, dann ein Lachen, als Frau Maren mit den Deckeln ihrer Töpfe einfiel. Das Dorf klang wie ein großer, lebendiger Küchenschrank. Die Zeitglocke blieb still, aber der Frost auf ihrem Eisen begann zu tropfen.`,
        `Nika stellte sich auf die Stufen und bedeutete allen, innezuhalten. „Zusammen“, sagte sie. „Noch einmal. Alle gleichzeitig.“ Sie hob die Laterne. Die ersten Töne waren ein Durcheinander. Dann fand Tilda einen Rhythmus, und die anderen folgten. Pelle holte mit den Löffeln das Tempo. Zum ersten Mal seit dem ersten Advent hörte Nika den Herzstern summen.`,
        `Die Glocke schlug. Einmal. Der Zeiger sprang von 23:59 auf 23:59:30. Nicht Mitternacht. Aber genug.`,
        `In der Kiste erwachten zwei Funken gleichzeitig und verschmolzen zu einem. Der zehnte war warm wie eine Handvoll Hände.`
      ]
    },
    {
      day: 11,
      title: "Der unvollendete Schlitten",
      teaser: "In Nikolaus' Werkstatt steht ein Schlitten, der nie fertig wurde. Diesmal fehlt nur ein Helfer.",
      location: "Die Werkstatt am Sternenbach",
      characters: ["nika", "nikolaus", "tilda"],
      spark: "Hilfe annehmen",
      paragraphs: [
        `Hinter der letzten Werkbank, unter einer Decke aus Staub und alten Plänen, stand ein Schlitten. Nika hatte ihn einmal für ein Regal gehalten, bis sie die Kufen aus poliertem Metall erkannte. „Der ist schön“, sagte sie. Nikolaus wischte mit dem Ärmel über das Holz. „Er sollte in dem Jahr fertig werden, in dem ich zum letzten Mal selbst fliege.“`,
        `„Du willst nicht mehr fliegen?“ Nikolaus schwieg. Der Schlitten war zur Hälfte gebaut. Eine Lehne fehlte, die Verzierungen waren nur Bleistift. Tilda klopfte auf die Kufen. „Die sind gut. Ein bisschen zu gut für ein Museum.“`,
        `Nika nam einen Lappen und begann zu putzen. Nikolaus wollte protestieren, doch sie schüttelte den Kopf. „Du hast gesagt, du brauchst Hilfe. Ich habe es gehört.“ Tilda holte Werkzeug. Pelle kam mit der Tasche voller Schrauben, die er irgendwann gefunden hatte.`,
        `Sie arbeiteten den ganzen Nachmittag. Nikolaus schnitzte die fehlende Lehne, und seine Hände wurden ruhiger, je länger er arbeitete. Als Tilda die letzte Schraube festzog, sagte er: „Ich habe den Schlitten nie fertig gebaut, weil ich glaubte, dann endgültig zu alt zu sein.“`,
        `Tilda legte den Schraubenschlüssel weg. „Du bist nicht zu alt. Du bist zu allein mit der Liste.“`,
        `Der elfte Funke lag unter dem Sitz, als wäre er immer dort gewesen. Er leuchtete wie eine Werkstattlampe, die jemand vergessen hat auszuschalten.`
      ]
    },
    {
      day: 12,
      title: "Das Mädchen im Fenster",
      teaser: "Nika begegnet ihrem eigenen Spiegelbild. Es stellt die Frage, die sie sich nicht gestellt hat.",
      location: "Winterhain",
      characters: ["nika", "stille"],
      spark: "Sich selbst sehen",
      paragraphs: [
        `Am zwölften Dezember fror der Brunnen in der Gasse vor Nikas Haus zu. Der Schnee legte sich auf den Rand, und in der Mitte bildete sich ein Fenster aus Eis. Nika kniete davor, um das letzte Wasser abzufüllen. Als sie aufsah, sah sie sich selbst. Aber das Gesicht im Eis war nicht einfach ihr Gesicht. Es war die Nika von vor drei Wintern, mit einer Mütze, die noch zu groß war.`,
        `„Du bist nicht die alte Frau“, sagte das Spiegelbild. Nika zuckte zusammen. „Du klingst wie es.“ „Ich bin nur die Angst, die du vor ihr hast. Setz dich. Es ist kalt.“`,
        `Nika setzte sich in den Schnee. Sie erzählte dem Mädchen von der Kiste mit den Funken, von der grauen Gestalt, von der Treppe, vor der sie sich fürchtete. Das Mädchen hörte zu, ohne ihr zu widersprechen. „Und wenn du am Ende nicht der Sternwärter bist?“, fragte es. „Wenn du einfach Nika bleibst?“`,
        `Nika dachte an ihre Großmutter, an den roten Mützenrand, den sie jeden Morgen zurechtrückte. Sie dachte an den Herzstern, der ihre Großmutter geliebt hatte. Sie dachte an die vielen Dinge, die sie noch nicht konnte. „Ich weiß nicht“, sagte sie.`,
        `Als sie aufsah, war das Eis nur noch ein Stück gefrorenes Wasser. Aber auf ihrem Handschuh lag der zwölfte Funke, klein und rund wie ein Spiegel, der niemanden vergleicht.`
      ]
    },
    {
      day: 13,
      title: "Die Nacht der leisen Wünsche",
      teaser: "Die Kinder von Winterhain schreiben Wünsche an die Tanne. Einer ist aus grauem Papier.",
      location: "Winterhain",
      characters: ["nika", "pelle", "stille"],
      spark: "Wünsche hören",
      paragraphs: [
        `Am dreizehnten Dezember hängten die Kinder von Winterhain ihre Wünsche an die große Tanne. Es war ein altes Fest, älter als der Zimtmarkt. Die Wünsche waren keine Bestellungen. „Ich möchte, dass Papa einmal mit mir den Schlitten zieht“, stand auf einem Zettel. „Dass der Winter etwas länger bleibt“, auf einem anderen. Ein Junge hatte nur gemalt: einen Schneemann mit einer Sonne darüber.`,
        `Nika ging mit einer Laterne von Ast zu Ast und las die Wünsche. Sie hängte keine eigenen Wünsche auf. Sie hatte noch keinen Namen dafür.`,
        `Zwischen zwei Zweigen, dort, wo die Tanne sich zum Wald öffnete, fand sie ein Papier, das nicht an einem Band befestigt war. Es war grau, wie Rauch, und kalt. „Ich wünsche mir, dass mich jemand sieht.“ Kein Name. Keine Schrift, die sie kannte.`,
        `Pelle kam mit einem Wunsch in der Hand, auf dem „mehr Kekse“ stand. „Soll ich den hier auch aufhängen?“ Nika schüttelte den Kopf. Sie wickelte das graue Papier in ihre Mütze und steckte es in die Tasche.`,
        `Später, als alle ins Haus gingen, blieb Nika noch am Rand der Tanne stehen. Zwischen den Bäumen stand die Gestalt. Zum ersten Mal schien sie zu warten, bis Nika sie ansah. Nika nickte. Die Gestalt nickte nicht zurück, aber ein kleiner Funke löste sich aus dem grauen Papier und sank in die Kiste. Er war leise wie ein ausgesprochener Wunsch.`
      ]
    },
    {
      day: 14,
      title: "Der Graue Gast",
      teaser: "Nika folgt dem grauen Papier bis an den Waldrand. Dort spricht zum ersten Mal der Nebel.",
      location: "Das Tannenthal",
      characters: ["nika", "stille"],
      spark: "Sehen",
      paragraphs: [
        `Das graue Papier in Nikas Tasche wurde an diesem Abend so kalt, dass sie es herausnehmen musste. Es zeigte nicht nach Norden. Es zog. Sie folgte ihm durch die Gassen, an den Werkstätten vorbei, bis dorthin, wo die letzten Laternen von Winterhain stehen. Die Gestalt war schon da.`,
        `Aus der Nähe war sie nicht mehr nur ein Schatten. Nika erkannte ein Gesicht aus Nebel, zwei ruhige Lichter als Augen und Hände, die vor Kälte zitterten. „Du hast meine Karte gelesen“, sagte der Gast. Die Stimme war viele leise Stimmen. „Seit Jahren hat niemand mehr nach ihr gesucht.“`,
        `Nika hätte weglaufen können. Sie trat einen Schritt näher. „Ich sehe dich.“ Die Lichter im Nebel wurden größer. Der Gast wich zurück, als hätte sie ihn geblendet. „Nicht“, sagte er. „Nicht so. Ich bin nicht zum Anschauen gemacht.“`,
        `„Ich schaue nicht, weil du schön bist“, sagte Nika. „Ich schaue, weil du da bist.“ Sie hielt die Laterne zwischen ihnen, damit sie beide das Gesicht des anderen sehen konnten. Der Gast war traurig. Es war eine Traurigkeit, die nicht wehtat, sondern müde machte.`,
        `Eine Weile sagte niemand etwas. Dann nahm der Gast etwas aus seiner Nebeltasche: ein kleines Stück Papier, das einmal ein Brief gewesen war. „Sie haben vergessen, mir einen Platz zu geben“, sagte er. „Ich habe nicht das Licht genommen. Ich wollte nur sehen, wie es ist, wenn es warm wird.“`,
        `Der vierzehnte Funke legte sich in Nikas Hand. Er war grau, aber warm.`
      ]
    },
    {
      day: 15,
      title: "Die verlorene Geschichte",
      teaser: "Der Gast war der erste Bewohner von Winterhain. Er braucht nur eine Erinnerung, um wieder sichtbar zu werden.",
      location: "Das Schnee-Archiv",
      characters: ["nika", "hulda", "stille"],
      spark: "Verstehen",
      paragraphs: [
        `Im Schnee-Archiv legte Hulda zwei Kerzen mehr auf den Tisch. Der Graue Gast saß auf dem Stuhl, der normalerweise leer blieb, und der Frost auf den Regalen wich ein Stück zurück. „Erzähl es noch einmal“, sagte Hulda. „Diesmal nicht als Rätsel.“`,
        `Der Gast faltete seine Hände. „Vor vielen Jahren gab es hier ein Tal ohne Fenster. Kein Licht, keine Weihnacht. Nur die lange Nacht und mich. Eines Tages kam ein Mann mit einem Schlitten voller Holz. Er sah mich und erschrak. Dann setzte er sich ans Feuer und sagte: ‚Ich kenne dich nicht. Willst du dich dazusetzen?‘“ Der Gast hielt inne. „Mehr war nicht nötig.“`,
        `Nika hörte die Kerzen knistern. „Und dann?“ – „Dann kamen mehr. Sie bauten Häuser. Sie gaben mir einen Platz am Feuer, jedes Jahr. Sie nannten mich den stillen Gast. Es war ein gutes Gefühl, einen Namen zu haben, auch wenn niemand ihn kannte.“`,
        `Hulda blätterte in dem alten Buch. „Manche von uns haben dich vergessen. Nicht aus Bosheit. Sie hatten einfach keine Zeit mehr, leise zu sein.“ Der Gast nickte. „Ich kenne Zeit. Ich habe genug.“`,
        `Nika legte das graue Papier auf den Tisch. „Ich wünsche mir, dass mich jemand sieht. Steht da.“ Der Gast sah sie an. „Ich sehe dich“, sagte sie noch einmal. „Das ist nicht dasselbe wie gesehen werden“, flüsterte er. Aber die Lichter in seinen Augen wurden ein wenig wärmer.`,
        `Der fünfzehnte Funke blieb auf der Tischmitte liegen, wie ein Tropfen Licht auf einem alten Brief.`
      ]
    },
    {
      day: 16,
      title: "Ein Platz am Feuer",
      teaser: "Das Dorf rückt zusammen. Hulda stellt einen Stuhl an den Ofen, der schon lange leer steht.",
      location: "Das Dorfzentrum",
      characters: ["nika", "nikolaus", "hulda", "pelle", "stille"],
      spark: "Gastfreundschaft",
      paragraphs: [
        `Am sechzehnten Dezember kam der Graue Gast zum ersten Mal freiwillig in das Dorf. Nikolaus wartete am Dorfplatz, die Hände hinter dem Rücken, die Mütze in der Hand. „Ich habe es nicht gewusst“, sagte er. „Ich hätte dich einladen müssen.“ Der Gast antwortete nicht sofort. Dann neigte er den Kopf.`,
        `Hulda hatte in der Nähe des Ofens einen Stuhl aufgestellt, einen alten aus Eichenholz, mit einem roten Kissen. „Der gehörte meiner Großmutter“, sagte sie. „Sie hätte es gut gefunden, wenn jemand ihn benutzt.“ Pelle brachte einen Lebkuchenstern, den er zuvor zwei Minuten lang angestarrt hatte, um sicherzugehen, dass er ihn wirklich hergeben wollte.`,
        `Der Gast setzte sich langsam. Das Feuer knisterte. Für einen Moment wurde der ganze Raum so still, dass man die Flocken an den Fenstern hören konnte. Dann begann Nikolaus, eine Geschichte zu erzählen. Er erzählte schlecht und mit Pausen, und alle hörten zu.`,
        `Der Nebel um den Gast wurde ein bisschen dünner. Nika sah, dass er lächelte, oder was ein Nebelgesicht tut, wenn es lächeln möchte. Der sechzehnte Funke fiel in die Kiste, als der Gast zum ersten Mal seinen Lebkuchen aß.`,
        `Als es Zeit zum Gehen war, sagte er: „Ich komme wieder.“ Nikolaus stellte den Stuhl nicht weg.`
      ]
    },
    {
      day: 17,
      title: "Der Sturm über Winterhain",
      teaser: "Ein Blizzard reißt am Turm. Das Dorf hält zusammen – und der stille Gast lernt, dass Hilfe auch angenommen werden muss.",
      location: "Der Herzstern-Turm",
      characters: ["nika", "nikolaus", "tilda", "pelle", "donner", "stille"],
      spark: "Zusammenarbeit",
      paragraphs: [
        `Am siebzehnten Dezember wachte Winterhain unter einem Himmel auf, der keine Sterne mehr hatte. Der Sturm kam von Norden, so schnell, dass die Zeitglocke schwang. Auf dem Turm löste sich der Herzstern aus seiner Halterung. Nika sah es durch das Fenster: einen grauen Umriss im Schneetreiben, der sich in der Luft drehte.`,
        `Nikolaus rief das Dorf zusammen. Tilda holte Seile und Klammern. Pelle stopfte die Taschen mit allem, was lose war. Donner stellte sich vor die Tür und senkte die Geweihe gegen den Wind. Nika kletterte mit Nikolaus den Turm hinauf. Der Sturm riss an ihrem Mantel, als wollte er sie davon tragen.`,
        `Unter ihnen breitete sich der Nebel aus. Der Graue Gast stand im Schnee, die Arme ausgebreitet, und der Wind wurde um ihn herum leiser. „Ich kann ihn nicht aufhalten“, rief er. „Aber ich kann ihm zuhören.“ Nikolaus packte das Seil. Tilda warf die Klammer hinauf. Nika hielt den Stern fest, während Pelle von unten rief, wohin sie treten sollte.`,
        `Als die Halterung wieder fest war, war der Sturm nicht vorbei. Aber das Dorf stand. Der Gast hatte den Schnee aus den Türen gehalten, Donner hatte die Kinder in die Werkstatt gebracht, Hulda hatte tausend Tassen Tee gekocht. Nika hörte Nikolaus lachen, zum ersten Mal seit Wochen.`,
        `Der siebzehnte Funke lag im Schnee unter dem Turm. Er war kühl und stark.`
      ]
    },
    {
      day: 18,
      title: "Das Licht im Schnee",
      teaser: "Der Sternenkristall verschwindet unter den Flocken. Alle suchen. Nika sieht etwas, das nur sie sehen kann.",
      location: "Der Herzstern-Turm",
      characters: ["nika", "tilda", "pelle", "donner"],
      spark: "Hoffnung",
      paragraphs: [
        `Nach dem Sturm war der Himmel klar und der Schnee überall. Der Herzsternenkristall lag irgendwo zwischen den Trümmern am Turm und dem Eingang zur Werkstatt. Nikolaus ordnete Suchtrupps ein. Tilda ging mit dem Lichtmesser, Donner schnüffelte am Boden, Pelle hob jedes Stück Glas auf, das er finden konnte.`,
        `Stundenlang gruben sie. Die Kälte kroch in die Handschuhe. Nika sah den Schlitten vor sich, den sie gerade erst repariert hatten, und den leeren Platz im Stern. Sie war müde. Sie wollte glauben, dass es genug war, es versucht zu haben.`,
        `Dann sah sie das Glimmen. Nicht groß. Nur ein winziger goldener Punkt im Schnee, dort, wo die Laterne ihrer Großmutter gestanden hatte. Sie grub ohne Handschuhe. Ihre Finger brannten. Es war kein Kristall. Es war eine Scherbe.`,
        `„Tilda!“ rief sie. Tilda kam und hielt das Lichtmesser an die Scherbe. Der Zeiger schlug bis zum Anschlag aus. „Das ist nur ein Stück“, sagte Tilda. Nika hielt die Scherbe in der Hand. Sie warf einen Schatten, der größer war als sie. „Es reicht für den Anfang“, sagte sie.`,
        `Donner schnaubte. Im Schnee vor ihm leuchtete eine Linie auf, die in Richtung Turm lief. Der achtzehnte Funke bewegte sich aus dem Boden, als hätte er auf diesen Moment gewartet.`
      ]
    },
    {
      day: 19,
      title: "Die letzte Tür",
      teaser: "Oben im Turm gibt es eine Tür ohne Schloss. Nika muss eine Entscheidung treffen, die sie nicht mit einem Schlüssel lösen kann.",
      location: "Der Herzstern-Turm",
      characters: ["nika", "nikolaus"],
      spark: "Mut",
      paragraphs: [
        `Die oberste Kammer des Herzstern-Turms hatte eine Tür, die Nika nie zuvor gesehen hatte. Sie war aus dunklem Holz, mit Sternen beschlagen, und hatte kein Schloss. In der Mitte war ein Abdruck, gerade groß genug für eine Laterne. „Nur wer sein eigenes Licht teilt, kann hinein“, las Nikolaus vor. Er sah Nika an. „Die Worte standen schon da, als ich den Turm zum ersten Mal betrat.“`,
        `Nika hielt die rote Laterne ihrer Großmutter im Arm. Sie war nicht das größte Licht in Winterhain. Aber es war ihr Licht. Wenn sie es in die Tür stellte, würde sie im Dunkeln stehen.`,
        `„Ich kann es nicht“, flüsterte sie. Nikolaus lehnte sich an die Wand. „Ich auch nicht. Deshalb habe ich die Tür nie geöffnet.“ Sie standen eine Weile vor dem Holz. Nika dachte an die Treppe, an den Knopf in ihrer Tasche, an das Mädchen im Eis. Sie dachte an die Angst, die nie ganz verschwand, sondern nur leiser wurde.`,
        `Dann stellte sie die Laterne in den Abdruck. Das Licht blieb nicht in der Tür. Es breitete sich aus, lief über die Sternenbilder an der Wand und füllte den Flur. Nika stand im Dunkeln und fühlte sich seltsam leicht.`,
        `Die Tür öffnete sich. Nikolaus nahm ihre Hand. „Das war nicht Mut“, sagte sie. „Doch“, sagte er. „Mut ist nicht, keine Angst zu haben. Mut ist, die Laterne trotzdem abzugeben.“`,
        `Der neunzehnte Funke folgte ihnen in die Kammer. Er leuchtete rot wie die Mütze auf Nikas Kopf.`
      ]
    },
    {
      day: 20,
      title: "Was der Stern wirklich braucht",
      teaser: "In der Sternenkammer steht eine Inschrift. Sie verändert alles, was Nika über das Sammeln geglaubt hat.",
      location: "Die Sternenkammer",
      characters: ["nika", "nikolaus", "tilda", "hulda"],
      spark: "Begreifen",
      paragraphs: [
        `Die Sternenkammer war ein Raum aus Glas und Eis. In der Mitte schwebte der Herzstern in einer Halterung aus Messing, so groß wie ein Schlitten, dunkel bis auf die Stelle, an der Nika die Scherbe eingesetzt hatte. Die übrigen Splitter ordneten sich um ihn wie ein unfertiges Lied.`,
        `An der Rückwand war eine Inschrift. Tilda hielt die Kerze hoch, und Nika las langsam: „Der Stern leuchtet nicht von den Funken, die wir sammeln. Er leuchtet von denen, die wir teilen.“`,
        `Niemand sagte etwas. Nika zählte die Funken in der Kiste. Neunzehn. Fünf fehlten noch. Sie hatten jeden Tag gesucht, geholfen, zugehört. Was, wenn die Funken nicht das waren, was sie dachte?`,
        `Hulda trat aus dem Schatten. „Vierundzwanzig Funken“, sagte sie. „Aber nicht vierundzwanzig Aufgaben. Vierundzwanzig Nächte, in denen jemand beschlossen hat, nicht allein zu bleiben.“ Nikolaus sah auf seine Schuhe. Tilda drehte den Schraubenschlüssel in der Hand. Der Stern über ihnen summte ganz leise.`,
        `„Er braucht die letzte Nacht“, flüsterte Nika. „Und er braucht jemanden, der kommt.“ Sie dachte an das graue Papier. Der zwanzigste Funke sprang aus ihrer Hand in die Kiste, und der Stern zitterte, als hätte er einen Atemzug genommen.`
      ]
    },
    {
      day: 21,
      title: "Die Nacht vor Heiligabend",
      teaser: "Nikolaus schnitzt etwas Kleines. Nika lernt, dass Warten auch ein Geschenk sein kann.",
      location: "Die Werkstatt am Sternenbach",
      characters: ["nika", "nikolaus"],
      spark: "Zeit",
      paragraphs: [
        `Am einundzwanzigsten Dezember war die Werkstatt leer. Keine Listen, keine Hämmer, kein Pelle, der zwischen den Regalen hindurchfuhr. Nikolaus saß an der Werkbank und schnitzte an einem kleinen Stück Holz. Nika setzte sich auf den Stuhl daneben. Sie hatten beschlossen, den Stern in drei Tagen zu entzünden. Bis dahin gab es nichts mehr zu reparieren.`,
        `„Ich kann nicht schlafen“, sagte Nika. „Ich denke an all die Dinge, die schiefgehen können.“ Nikolaus hielt den Holzstern gegen das Licht. „Das ist der Unterschied zwischen mir und dir. Ich denke an all die Dinge, die ich nicht mehr schaffe.“`,
        `Er reichte ihr das Holz. Es war ein Stern, schief und unvollkommen. „Ich habe gelernt, dass ein Geschenk nicht fertig sein muss, wenn man es gibt. Es muss nur jemandem gehören.“ Nika drehte den Stern in den Händen.`,
        `Sie blieben so sitzen, bis das Feuer herunterbrannte. Durch das Fenster sah Nika, wie der Schnee langsam fiel und irgendwo draußen ein grauer Gast durch die Nacht ging. Zum ersten Mal an diesem Winter hatte sie das Gefühl, dass Warten nicht dasselbe war wie Stillstand.`,
        `Der einundzwanzigste Funke war klein und rund. Er leuchtete nicht hell. Er leuchtete lange.`
      ]
    },
    {
      day: 22,
      title: "Das Herzstern-Fest",
      teaser: "Das Dorf feiert, 22 Funken glühen. Doch am Rand des Festes steht der Gast allein im Dunkeln.",
      location: "Der Marktplatz",
      characters: ["nika", "nikolaus", "tilda", "pelle", "donner", "hulda", "stille"],
      spark: "Feiern",
      paragraphs: [
        `Am zweiundzwanzigsten Dezember verwandelte sich der Marktplatz in ein Lichtermeer. Jede Hütte trug eine Laterne, jedes Fenster eine Kerze. Pelle hatte eine Girlande aus alten Knöpfen zwischen den Bäumen gespannt. Tilda hatte Kerzenhalter gebaut, die aussahen wie kleine Sternenschiffe. Nikolaus stand vor dem Brunnen und sah beinahe wieder wie der Nikolaus aus, an den alle sich erinnerten.`,
        `Nika trug die Kiste mit den zweiundzwanzig Funken zum Stern. Das Dorf sang. Die Glocke schlug halb neun. Über dem Turm zeigte sich zum ersten Mal wieder ein Streifen Polarlicht.`,
        `Doch als der erste Funke im Stern aufging, sah Nika zum Waldrand. Der Graue Gast stand allein unter den Bäumen. Er war gekommen, aber die vielen Stimmen und Lichter hatten ihn wieder an den Rand gedrängt. Niemand hatte ihn in der Menge gesehen. Die Lichter in seinen Augen waren noch da, aber sie sahen zu, wie das Fest ohne ihn begann.`,
        `Nika spürte einen Stich. Sie hätte zu ihm gehen können. Aber sie hatte die Kiste in der Hand, und alle warteten, und der Stern musste doch leuchten. Sie blieb stehen.`,
        `Der zweiundzwanzigste Funke war der letzte, der von selbst in die Kiste fiel. Er war schön und hell. Aber er schmeckte nach etwas, das fehlte.`
      ]
    },
    {
      day: 23,
      title: "Der letzte Funke",
      teaser: "Nika geht noch einmal zum Waldrand. Zum ersten Mal nimmt der stille Gast eine Hand.",
      location: "Das Tannenthal",
      characters: ["nika", "stille", "nikolaus"],
      spark: "Annehmen",
      paragraphs: [
        `Am dreiundzwanzigsten Dezember schlich Nika noch vor dem Morgen aus dem Haus. Der Schnee war blau, wie er nur vor dem ersten Licht ist. Sie hatte das graue Papier aus der Tasche genommen und auf die Rückseite geschrieben: „Ich sehe dich. Du gehörst dazu.“ Dann ging sie zum Waldrand.`,
        `Der Graue Gast stand dort, als hätte er die ganze Nacht gewartet. „Du bist gekommen“, sagte er. „Ich hätte früher kommen sollen“, sagte Nika. Sie hielt ihm das Papier hin. Er las langsam. Seine Finger zitterten. „Ich weiß nicht, wie das geht. Wie man zu einem Fest gehört.“`,
        `„Ich auch nicht“, sagte Nika. Sie streckte die Hand aus. Der Nebel war kalt und weich wie Schnee, der gerade fällt. Der Gast nahm ihre Hand. Für einen Moment sah er aus wie ein Junge, dann wie ein Greis, dann wieder wie Nebel. „Dann gehen wir zusammen“, sagte Nika.`,
        `Als sie das Dorf erreichten, wartete Nikolaus am Tor. Er hatte zwei Laternen dabei. Er gab dem Gast eine. „Willkommen“, sagte er. Das Wort war leise. Der Gast nickte. Ein Funke löste sich aus ihrer verschränkten Hand und sank in die Kiste.`,
        `Der dreiundzwanzigste Funke war grau und golden zugleich. Im Herzstern kam ein Zittern auf. Aber das Licht blieb noch dunkel. „Es fehlt noch einer“, flüsterte Tilda. Nika sah den Stern an. „Nein“, sagte sie. „Es fehlt noch jemand.“`
      ]
    },
    {
      day: 24,
      title: "Heiligabend in Winterhain",
      teaser: "Das Dorf nennt den Gast bei seinem Namen. Der Herzstern entzündet sich – und die Zeit beginnt wieder zu gehen.",
      location: "Der Herzstern-Turm",
      characters: ["nika", "nikolaus", "tilda", "pelle", "donner", "hulda", "stille"],
      spark: "Gemeinsam",
      paragraphs: [
        `Am vierundzwanzigsten Dezember versammelte sich ganz Winterhain auf dem Turmplatz. Die Kufen von Nikolaus' repariertem Schlitten glänzten im Laternenlicht. Donner stand vor dem Schlitten, die Geweihe voller kleiner Lichter. Tilda hielt die Kiste mit den dreiundzwanzig Funken. Pelle hielt die Kerzen. Hulda hielt das alte Buch.`,
        `Nika stand neben dem Grauen Gast. Sie hatte ihre rote Mütze abgenommen und ihm auf die Schulter gelegt. „Du brauchst keinen Namen“, sagte sie. „Aber wenn du willst, können wir dir einen geben.“ Das Dorf wartete. Der Gast sah in die vielen Gesichter. Zum ersten Mal wirkte er nicht klein. Er wirkte wie jemand, der lange genug im Schnee gestanden hatte.`,
        `„Stille“, sagte er. „Nennt mich Stille.“ Nikolaus trat vor. „Willkommen, Stille. Willkommen zu Hause.“ Das Dorf sagte es ihm nach. Nicht sehr laut. Aber alle zusammen.`,
        `Der vierundzwanzigste Funke entstand nicht in der Kiste. Er entstand im Herzstern selbst. Er war kein goldenes Licht, sondern ein sanftes, dunkles Leuchten, das sich mit den anderen verband. Der Stern öffnete die Augen. Die Zeitglocke schlug Mitternacht.`,
        `Das Licht lief über das Dorf, über die Dächer, über den Wald und in den Himmel. Die Aurora wurde zu einer Brücke. Nikolaus nahm die Zügel. Donner schüttelte die Geweihe. Der Schlitten hob ab.`,
        `Nika blieb mit Stille auf dem Turm zurück. Sie sah zu, wie die Lichter von Winterhain über die Welt flogen. „Und was machen wir jetzt?“, fragte Stille. Nika reichte ihm einen kleinen Holzsstern. „Jetzt lernen wir, wie man bleibt.“`,
        `In dieser Nacht war der Himmel voller Nordlicht. Und irgendwo in der Welt schrieb ein Kind einen Wunsch auf ein Stück Papier, das niemand wegwarf.`
      ]
    }
  ]
};
