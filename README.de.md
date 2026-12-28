# PDF Smithy

**PDFs zusammenfügen, verkleinern und schwärzen, ohne etwas hochzuladen.** Für macOS, Windows und Linux, auf Deutsch und Englisch.

[English](README.md) · Deutsch

![PDF Smithy](assets/screenshot.webp)

## Was die App kann

- Fügt PDFs zusammen, sortiert, dreht, teilt und verkleinert sie. Auch Fotos und Scans (JPEG, PNG) werden zu Seiten.
- Macht aus Word-, Excel- und PowerPoint-Dateien PDFs, mit einem Office-Programm auf dem Computer (siehe unten).
- Schwärzt wirklich: Was unter einem Feld liegt, wird aus der Datei entfernt, und das Ergebnis wird geprüft.
- Hält Dateien unter einer Größe, etwa 10 MB für eine E-Mail.
- Bringt unfertige Arbeit nach dem Schließen oder einem Absturz zurück.
- Erweitert: Formulare ausfüllen und unterschreiben, suchen und schwärzen, Lesezeichen, Seitenzahlen, Stempel,
  Texterkennung, Seiten als Bilder, Passwörter und Projekte.

## Download

Die Datei für das eigene System steht unter [Neueste Version](https://github.com/JustSomeInu/pdf-smithy/releases/latest). Alles Nötige ist enthalten, außer für Word-, Excel- und PowerPoint-Dateien (siehe unten).

| System | Datei |
| --- | --- |
| macOS (Apple-Chip) | `PDF-Smithy_<Version>_aarch64.dmg` |
| Windows (64 Bit) | `PDF-Smithy_<Version>_x64-setup.exe` |
| Linux (64 Bit) | `PDF-Smithy_<Version>_amd64.AppImage` |

Der [Smithy Hub](https://github.com/JustSomeInu/smithy-hub/releases/latest) installiert und aktualisiert alle Smithy-Apps an einem Ort.

Zum Prüfen eines Downloads `SHA256SUMS.txt` von derselben Seite daneben legen und
`sha256sum -c --ignore-missing SHA256SUMS.txt` ausführen (macOS: `shasum -a 256 -c --ignore-missing SHA256SUMS.txt`).
Unter Windows das Ergebnis von `Get-FileHash <Datei>` in PowerShell mit der Liste vergleichen.

### Erster Start

Die Apps sind nicht mit einem bezahlten Zertifikat signiert, deshalb warnen macOS und Windows einmal.

- **macOS:** Die App öffnen und die Warnung schließen. Dann unter **Systemeinstellungen → Datenschutz & Sicherheit**
  bis zum Hinweis auf PDF Smithy blättern und **Dennoch öffnen** wählen.
- **Windows:** Erscheint SmartScreen, **Weitere Informationen** und dann **Trotzdem ausführen** wählen.
- **Linux:** Die `.AppImage` ausführbar machen (Dateieigenschaften oder `chmod +x`) und starten.

### Aktualisieren

Die neue Version über die alte installieren: die neue `-setup.exe` ausführen, die App in den Programmen ersetzen oder
die `.AppImage` austauschen. Einstellungen bleiben erhalten.

## So geht es

1. **Hinzufügen** drücken oder PDFs und Fotos ins Fenster ziehen. Jede Seite erscheint als kleines Bild.
2. Seiten in die richtige Reihenfolge ziehen. Ausgewählte Seiten lassen sich drehen, verdoppeln oder löschen; dazu gibt es eine **Leere Seite**.
3. Unten das Ergebnis wählen: ein PDF, eine Datei pro Seite oder nur die ausgewählten Seiten.
4. Festlegen, wie stark verkleinert wird oder unter welcher Größe die Datei bleiben soll.
5. Unter **Speichern als** den Ort mit einem Klick auf den Pfad wählen, dann **PDF exportieren** drücken.

**Word-, Excel- und PowerPoint-Dateien** (`.docx`, `.doc`, `.odt`, `.rtf`, `.xlsx`, `.xls`, `.ods`, `.pptx`, `.ppt`, `.odp`)
werden genauso hinzugefügt. Ein Office-Programm auf dem Computer wandelt sie um: [LibreOffice](https://www.libreoffice.org/download/)
(kostenlos), unter Windows auch Microsoft Office, auf dem Mac auch Pages, Numbers und Keynote. Tabellen bekommen
die Seiten, die sie beim Drucken hätten. Das Original bleibt unverändert. Fehlen Schriften auf dem Computer, können Zeilen anders umbrechen.

**Schwärzen:** In **Erweitert** Felder über die Stellen ziehen, die niemand sehen soll, und exportieren. Text und
Bilder darunter werden aus der Datei entfernt, nicht nur verdeckt.

**Viele Dateien:** Auf der Startseite oder in **Erweitert** neben Vergleichen. Dieselben Schritte (Komprimierung,
Stempel, Seitenzahlen, Angaben entfernen) laufen über mehrere PDFs. Jedes wird als neue Datei gespeichert.

## Einstellungen erklärt

**Einfach** zeigt die Seiten und die Auswahl unten. **Erweitert** zeigt eine Seite groß, mit Werkzeugen und Bereichen
daneben. Beide arbeiten an denselben Seiten.

### Einfach

| Einstellung | Bedeutung |
| --- | --- |
| Voreinstellung | Stellt mehreres auf einmal ein, etwa **Für E-Mail (unter 5 MB)** oder **Archiv ohne Qualitätsverlust**. |
| Ergebnis | **Zusammenfügen** ergibt ein PDF, **Aufteilen** eine Datei pro Seite oder pro Anzahl von Seiten, **Herausnehmen** speichert nur ausgewählte Seiten. |
| Komprimierung | **Aus** lässt Bilder unverändert. **Ausgewogen** (anfangs) passt meistens, **Klein** ist für E-Mails. Text bleibt immer scharf. |
| Jede Größe / Unter … MB | Macht Bilder schrittweise gröber, bis jede Datei klein genug ist. Geht das nicht, sagt es die App. |
| Dokumentangaben entfernen | Entfernt Titel, Autor, Datum und Programm aus der Datei. Anfangs an. |
| Scans durchsuchbar machen | Liest den Text gescannter Seiten, damit er sich suchen und kopieren lässt. |
| Sprache der Scans | **Englisch** oder **Deutsch + Latein** für Deutsch, Französisch, Spanisch, Polnisch und andere Sprachen mit lateinischen Buchstaben. |

### Erweitert: Werkzeuge auf der Seite

| Werkzeug | Was es tut |
| --- | --- |
| Verschieben / Ansehen | Bewegt den Blick über die Seite. |
| Bereich schwärzen | Felder über Stellen ziehen, die niemand sehen soll. **Schwarz** lässt nichts übrig. **Verpixelt** und **Unscharf** entfernen den Inhalt auch, zeigen aber ein grobes Bild davon. |
| Markieren | Ein Textmarker in Gelb, Grün, Rosa oder Blau. |
| Ausfüllen | Füllt Formularfelder aus und setzt Text, Datum, Häkchen oder ein Bild der Unterschrift. Das ist keine digitale Signatur mit Zertifikat. |
| Ränder beschneiden | Schneidet die Ränder ab, auf einer oder allen Seiten. |

### Erweitert: Bereiche

| Bereich | Was er tut |
| --- | --- |
| Suchen und schwärzen | Findet ein Wort, E-Mail-Adressen, IBANs oder Kartennummern auf allen Seiten und merkt sie zum Schwärzen vor. **Ganzes Wort** und **Groß/klein beachten** grenzen die Suche ein. |
| Lesezeichen | Hinzufügen, umbenennen, sortieren, verschachteln oder löschen. |
| Formularfelder im Export | **Ausfüllbar lassen** behält das Formular, **Festschreiben** macht es zu normalem Seiteninhalt. |
| Seitenzahlen | Ort, erste Zahl, **Gesamtzahl zeigen** (3 / 12) und **Erste Seite auslassen**. Anfangs aus. |
| Stempel | Ein Wort oder Logo auf allen oder einigen Seiten, mit Ort, Größe, Deckkraft und Farbe. |
| Fotos und Scans | Seitengröße (**A4**, **Letter** oder **Wie das Foto**) und Rand für Fotos, die als Seiten dazukommen. |
| Seiten als Bilder | Speichert fertige Seiten als PNG (genau) oder JPEG (kleiner). Eine höhere Auflösung (DPI) ist schärfer und größer. **Senden an Image Smithy** öffnet sie danach dort, wenn es installiert ist und schon einmal geöffnet wurde. |
| Komprimierung | **Höchste Auflösung** und **JPEG-Qualität** bestimmen genau, wie Bilder kleiner werden. Bilder können grau werden, Kommentare und Formularfelder wegfallen. **Unbenutzte Teile entfernen** räumt Reste in der Datei auf. |
| Texterkennung (OCR) | Für diese Seite oder alle Scans. **Text daneben zeigen** hilft beim Prüfen. |
| Dokumentangaben | Zeigt und ändert Titel, Autor und andere Angaben der Datei. |
| Passwortschutz | Ein **Passwort zum Öffnen** und ein **Passwort für Berechtigungen** wie Drucken und Kopieren. Auch geschützte PDFs werden hier geöffnet. |
| Wenn fertig | Einen Ton abspielen, den Ordner öffnen oder den Computer in den Ruhezustand versetzen. Anfangs alles aus. |
| Projekt | Speichert die Arbeit für später. Gemerkt werden Dateien und Änderungen, nicht die Dateien selbst. **Unfertige Arbeit merken** bietet sie nach einem Absturz wieder an und ist anfangs an. |
| Updates | **Neue Versionen melden** ist anfangs aus. |

### Vergleichen

**Vergleichen** legt zwei PDFs nebeneinander und markiert die Unterschiede. Beide bleiben unverändert.
**Als PDF speichern** unter der Seitenliste hält das Ergebnis fest: beide Versionen jeder Seite nebeneinander, mit Markierungen.
Bei **Nur Unterschiede** fehlen die Seiten ohne Unterschiede.

## Datenschutz

Dateien verlassen den Computer nicht. Geladen wird nur das Modell für die Texterkennung, einmal pro Sprache, wenn
es zum ersten Mal gebraucht wird. Ist **Neue Versionen melden** an (anfangs aus), fragt die App GitHub einmal pro
Start, ob es eine gibt.

## Lizenz

Copyright © 2026 JustSomeInu. Freie Software unter der [GNU General Public License](LICENSE), Version 3 oder neuer,
ohne jede Gewährleistung. Hinweise für Entwickler und zu enthaltenen Teilen anderer stehen in der [englischen Fassung](README.md).
