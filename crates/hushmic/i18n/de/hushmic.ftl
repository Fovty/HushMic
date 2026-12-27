### German. The Sie form; "bereinigen" is "to clean", "nutzen" is what apps
### do with a microphone, "Infobereich" is the tray.

## Tray icon title and menu

tray-title = HushMic
tray-title-bypass = HushMic (Rauschunterdrückung aus)
tray-title-muted = HushMic (stumm)
tray-title-attention = HushMic (es gibt ein Problem)
tray-title-light = HushMic (leichtes Modell)
tray-title-unfiltered = HushMic (Rauschunterdrückung pausiert)
tray-status-attention = Es gibt ein Problem
tray-status-reconnecting = Verbindung wird wiederhergestellt…
tray-status-unplugged = { $device } nicht angeschlossen
tray-status-standin = { $device } nicht angeschlossen · { $standin } springt ein
tray-status-silent = { $mic } liefert keinen Ton
tray-tip = HushMic: { $state }
tray-tip-on = ein
tray-tip-off = aus
tray-tip-muted = stumm
tray-tip-bypass = Rauschunterdrückung aus
tray-tip-unfiltered = Rauschunterdrückung vorübergehend pausiert
tray-tip-attention = es gibt ein Problem
tray-status-light = Vorübergehend leichtes Modell
tray-status-unfiltered = Rauschunterdrückung vorübergehend pausiert
tray-status-cleaning = { $count ->
    [one] 1 Datei wird bereinigt…
   *[other] { $count } Dateien werden bereinigt…
}
tray-open = HushMic öffnen
tray-mode-suppress = Rauschunterdrückung
tray-mode-bypass = Rauschunterdrückung aus
tray-mode-mute = Stumm
tray-mode-off = HushMic ausschalten
tray-microphone = Mikrofon
tray-system-default = Systemstandard
tray-system-default-named = Systemstandard ({ $device })
tray-mic-absent = { $device } · nicht angeschlossen
tray-strength-menu = Stärke
tray-strength-gentle = Sanft
tray-strength-medium = Mittel
tray-strength-strong = Stark
tray-strength-maximum = Maximal
tray-quit-hushmic = HushMic beenden

## The window

rail-sections = Bereiche
rail-live = Live
rail-speakers = Lautsprecher
rail-files = Dateien
rail-settings = Einstellungen
rail-more = Mehr
rail-turn-off = HushMic ausschalten
rail-quit = HushMic beenden
rail-turn-off-about-tray = HushMic bleibt im Infobereich
rail-turn-off-about-running = HushMic läuft weiter
rail-quit-key = Strg+Q
quit-ask-title = HushMic beenden?
quit-ask-body = { $count ->
    [one] Beim Beenden verschwindet das HushMic-Mikrofon. Im Anruf ist dann Ihr eigenes Mikrofon direkt zu hören, mit allen Geräuschen.
   *[other] Beim Beenden verschwindet das HushMic-Mikrofon. Die Apps hören dann Ihr eigenes Mikrofon direkt, mit allen Geräuschen.
}
off-ask-title = HushMic ausschalten?
off-ask-body = { $count ->
    [one] Beim Ausschalten verschwindet das HushMic-Mikrofon. Im Anruf ist dann Ihr eigenes Mikrofon direkt zu hören, mit allen Geräuschen.
   *[other] Beim Ausschalten verschwindet das HushMic-Mikrofon. Die Apps hören dann Ihr eigenes Mikrofon direkt, mit allen Geräuschen.
}
off-ask-turn-off = Ausschalten
quit-ask-means = „Beenden“ schließt HushMic ganz.
off-ask-means-tray = „Ausschalten“ lässt HushMic im Infobereich, dort können Sie es wieder einschalten.
off-ask-means-running = „Ausschalten“ lässt HushMic weiterlaufen, damit Sie es wieder einschalten können.
quit-ask-files = { $count ->
    [one] 1 Datei wird noch bereinigt.
   *[other] { $count } Dateien werden noch bereinigt.
}
quit-ask-quit = Beenden
quit-ask-cancel = Abbrechen
pill-on = Ein
pill-bypass = Rauschunterdrückung aus
pill-muted = Stumm
pill-off = Aus
pill-starting = Startet
pill-reconnecting = Verbindet neu
pill-unfiltered = Pausiert
pill-stopped = Gestoppt
rail-mark-name = HushMic: { $state }
mark-needs-attention = HushMic: Es gibt ein Problem
launch-starting = Startet…
live-title-on = Hintergrundgeräusche werden entfernt.
live-title-ready = Bereit.
live-sub-no-app = Gerade nutzt keine App HushMic.
live-sub-apps-two = { $app1 } und { $app2 } nutzen HushMic.
live-sub-apps-many = { $count } Apps nutzen HushMic.
live-title-silent = { $mic } liefert keinen Ton.
live-title-silent-plain = Ihr Mikrofon liefert keinen Ton.
live-title-fallback = { $device } springt ein. { $mic } ist nicht angeschlossen.
live-title-fallback-plain = Ein anderes Mikrofon springt ein.
live-sub-silent = Prüfen Sie, ob es eingeschaltet ist.
live-title-bypass = Die Rauschunterdrückung ist aus.
live-sub-bypass = Apps hören Ihr Mikrofon unbearbeitet.
live-title-muted = Stumm.
live-sub-muted = Apps, die HushMic nutzen, hören nichts.
live-sub-muted-direct = { $count ->
    [one] { $apps } nutzt Ihr Mikrofon direkt und hört Sie weiterhin.
   *[other] { $apps } nutzen Ihr Mikrofon direkt und hören Sie weiterhin.
}
live-title-unfiltered = Rauschunterdrückung pausiert.
live-title-starting = HushMic startet.
live-sub-starting = Verbindung zum Mikrofon wird hergestellt…
live-title-reconnecting = Verbindung wird wiederhergestellt.
live-sub-reconnecting = Das Mikrofon wird neu eingerichtet…
live-sub-no-picture = Kein Bild mit dieser PipeWire-Version. Die Rauschunterdrückung arbeitet wie gewohnt.
live-title-off = HushMic ist aus.
live-title-stopped = Die Rauschunterdrückung läuft nicht.
live-stopped-tip = HushMic läuft gerade nicht.
live-title-running-again = Läuft wieder.
live-flapping-lead = HushMic startet sein Mikrofon immer wieder neu.
live-flapping-body = Vielleicht läuft das Soundsystem nicht stabil.
live-sub-off = Apps können HushMic nutzen, sobald es eingeschaltet ist.
live-mute = Stummschalten
live-muted = Stumm
live-apps-muted = Nichts (stumm)
live-apps-unfiltered = { $apps } · unbearbeitet
live-apps-unfiltered-none = Unbearbeitet
live-unmute = Stummschaltung aufheben
live-switch = Rauschunterdrückung
live-turn-on = HushMic einschalten
live-pic-on = HushMic entfernt Hintergrundgeräusche für Ihre Apps.
live-pic-ready = HushMic ist bereit. Keine App nutzt es.
live-pic-bypass = Die Rauschunterdrückung ist aus: Apps hören Ihr Mikrofon unbearbeitet.
live-pic-unfiltered = Die Rauschunterdrückung ist vorübergehend pausiert: Apps hören Ihr Mikrofon unbearbeitet.
live-pic-muted = Stumm: Apps, die HushMic nutzen, hören nichts.
live-pic-live = Ihr Mikrofon live, durch HushMic bereinigt.
live-pic-live-bypass = Die Rauschunterdrückung ist aus: Ihr Mikrofon live und unbearbeitet.
live-pic-live-unfiltered = Die Rauschunterdrückung ist vorübergehend pausiert: Ihr Mikrofon live und unbearbeitet.
live-pic-live-muted = Stumm: Ihr Mikrofon live, Apps hören nichts.
live-pic-starting = HushMic startet.
live-pic-off = HushMic ist aus.
live-pic-mic = Mikrofon: { $mic }
live-app-none = Gerade keine App
live-app-anon = Eine App
live-app-two = { $app1 }, { $app2 }
live-app-more = { $app } +{ $count }
live-apps-all = HushMic wird genutzt von: { $apps }
live-apps-hear = Was Apps hören
live-lane-playing = Wiedergabe
live-status = Status
live-status-ok = Alles in Ordnung.
live-status-pipewire-lead = HushMic erreicht PipeWire nicht.
live-status-pipewire-body = Das ist das Soundsystem, mit dem HushMic arbeitet.
live-status-down-body = HushMic versucht es weiter.
live-microphone = Mikrofon
live-system-default = Systemstandard
name-repeat = { $name } ({ $n })
live-system-default-now = Zurzeit: { $device }
live-mic-unplugged-note = Nicht angeschlossen · { $device } springt ein
live-mic-unplugged = Nicht angeschlossen
live-mic-remembered = HushMic merkt sich die Stärke für jedes Mikrofon.
live-mic-unplugged-title = { $mic } ist nicht angeschlossen.
live-mic-unplugged-body = Bis es wieder da ist, springt { $device } ein.
live-mic-absent-title = { $mic } ist nicht angeschlossen.
live-mic-absent-title-plain = Ihr Mikrofon ist nicht angeschlossen.
live-mic-absent-body = Schließen Sie es wieder an oder wählen Sie ein anderes Mikrofon.
live-mic-choose = Mikrofon wählen
live-mic-stuck-title = { $mic } verbindet sich nicht.
live-mic-stuck-title-plain = Ihr Mikrofon verbindet sich nicht.
live-mic-stuck-body = Ziehen Sie es ab und schließen Sie es wieder an.
live-mic-rerouted-title = Eine andere App übernimmt dieses Mikrofon immer wieder.
live-mic-rerouted-title-plain = Eine andere App übernimmt Ihr Mikrofon.
live-mic-rerouted-body = Schalten Sie in EasyEffects „Alle Eingänge verarbeiten“ aus oder schließen Sie hushmic_input dort aus.
live-strength = Stärke
live-strength-off = Aus
strength-gentle = Sanft
strength-medium = Mittel
strength-strong = Stark
strength-maximum = Maximal
strength-custom = Eigene
live-strength-gentle = Dämpft ein wenig. Der Raumklang bleibt größtenteils.
live-strength-medium = Deutlich leiser. Etwas Raumklang bleibt.
live-strength-strong = Die meisten Geräusche sind weg.
live-strength-maximum = Entfernt so viele Geräusche wie möglich. Die Pausen zwischen den Wörtern werden still.
live-strength-custom = Eigene Stärke von der Kommandozeile. Wählen Sie eine Stufe, um sie zu ersetzen.
live-strength-applies = Gilt, sobald die Rauschunterdrückung eingeschaltet ist.
live-strength-told-for = Stärke { $strength }, die Einstellung für { $mic }. { $caption }
live-strength-told = Stärke { $strength }. { $caption }
model-quality = Qualität
model-light = Leicht
live-light-now-title = Vorübergehend läuft das leichte Modell.
live-light-now-body = Ihr Computer ist ausgelastet. HushMic wechselt von selbst zu „Qualität“ zurück.
live-busy-title = Ihr Computer ist für die Rauschunterdrückung zu stark ausgelastet.
live-busy-body = HushMic macht von selbst weiter, sobald es geht.
live-always-light = Immer „Leicht“ nutzen
live-pipewire-title = HushMic erreicht PipeWire nicht.
live-pipewire-body = PipeWire ist das Soundsystem, mit dem HushMic arbeitet. Es muss laufen, und seine Kommandozeilenprogramme müssen installiert sein.
live-down-title = Das HushMic-Mikrofon läuft nicht.
live-down-body = HushMic versucht es weiter. Kommt es nicht zurück, zeigt die Diagnose, was fehlt.
live-old-pipewire = PipeWire auf diesem System ist zu alt für das Flatpak.
live-old-pipewire-body = Das Flatpak braucht PipeWire 0.3.72 oder neuer, hier läuft { $version }. Die anderen Pakete von HushMic funktionieren hier.
live-old-processor = Dieser Prozessor ist zu alt für das Flatpak.
live-old-processor-body = Das Flatpak braucht einen Prozessor mit AVX2 und FMA. Die anderen Pakete von HushMic funktionieren hier.
live-other-packages = Andere Pakete
live-try-again = Erneut versuchen
copy-diagnostics = Diagnose kopieren
copy-diagnostics-busy = Wird gesammelt…
copy-diagnostics-done = Kopiert
live-troubleshooting = Hilfe bei Problemen
live-replay-group = Die letzten 10 Sekunden
live-pic-replay = Die letzten 10 Sekunden, Wiedergabe durch HushMic.
live-pic-replay-original = Die letzten 10 Sekunden, Wiedergabe des Originals.
mic-st-listening-lead = HushMic merkt sich die letzten 10 Sekunden, solange „Live“ geöffnet ist.
mic-no-take-tip = Noch gibt es nichts abzuspielen. „Live“ merkt sich die letzten 10 Sekunden, solange es geöffnet ist.
mic-st-listening-body = Nichts wird gespeichert.
mic-st-collecting = Die letzten 10 Sekunden werden gesammelt…
mic-st-off = Abspielen geht nur, solange HushMic eingeschaltet ist.
mic-st-pipewire = Abspielen geht wieder, sobald PipeWire zurück ist.
mic-st-down = Abspielen geht wieder, sobald das HushMic-Mikrofon zurück ist.
mic-st-old-pipewire = Abspielen geht erst mit einer neueren PipeWire-Version.
mic-title-replaying = Wird wiederholt, bis Sie „Stopp“ drücken.
mic-sub-holding = Loslassen, um wieder HushMic zu hören.
mic-sub-latched = Noch einmal drücken, um wieder HushMic zu hören.
mic-st-seq-chosen = Abgespielt wird das Original.
mic-sub-connecting = Sobald HushMic Ihr Mikrofon hört, merkt es sich die letzten 10 Sekunden.
mic-sub-old-pipewire = Die Rauschunterdrückung arbeitet wie gewohnt.
mic-note-changed-lead = Ihre Einstellungen haben sich geändert,
mic-note-changed-body = deshalb sammelt HushMic die letzten 10 Sekunden neu.
mic-note-sequential-lead = Bei dieser Aufnahme lässt sich nicht an derselben Stelle umschalten.
mic-note-sequential-body = Beide Fassungen beginnen von vorn.
mic-warn-playback = HushMic konnte die Aufnahme nicht abspielen.
mic-warn-capture = Das Mikrofon war kurz weg. HushMic hört wieder zu.
mic-take-empty = Abspielen geht, sobald Ihr Mikrofon Ton liefert.
mic-level = Pegel
mic-level-quiet-note = Sehr leise.
mic-level-loud-note = Zu laut.
mic-level-quiet-advice = Erhöhen Sie die Eingangslautstärke in Ihren Soundeinstellungen.
mic-level-loud-advice = Verringern Sie die Eingangslautstärke in Ihren Soundeinstellungen.
mic-replay = Die letzten 10 Sekunden abspielen
live-replay-short = 10 s abspielen
mic-stop = Stopp
mic-hold = Für Original gedrückt halten
mic-hold-desc = Drücken zum Umschalten, halten zum Vergleichen.
mic-hold-space = Die Leertaste macht überall auf der Seite dasselbe.
mic-hold-seq = Original anhören
mic-hold-seq-desc = Drücken zum Wechseln. Beide Fassungen beginnen von vorn.
speakers-title-off = Die Bereinigung ist aus.
speakers-title-on = Was Sie hören, wird bereinigt.
speakers-title-ready = Bereit.
speakers-title-holding = Das Original wird abgespielt.
speakers-title-unplugged = { $output } ist nicht angeschlossen.
speakers-title-unplugged-plain = Ihr Ausgabegerät ist nicht angeschlossen.
speakers-title-paused = Bereinigung vorübergehend pausiert.
speakers-title-stopped = Die Bereinigung läuft nicht.
speakers-switch = Lautsprecher-Bereinigung
speakers-switch-desc = Solange sie eingeschaltet ist, gibt es zusätzlich die Ausgabe „HushMic Speakers“.
speakers-about = Bereinigt den Ton, den Apps abspielen, etwa die Stimmen der anderen in einem Anruf.
speakers-route = Wählen Sie „HushMic Speakers“ in der App oder in den Soundeinstellungen Ihres Systems als Ausgabe.
speakers-hold-desc = Drücken zum Umschalten, halten zum Vergleichen. Sie hören, was gerade läuft.
speakers-hold-off-tip = Geht nur, solange die Lautsprecher-Bereinigung eingeschaltet ist.
speakers-output = Ausgabe
speakers-play-to = Wiedergabe über
speakers-unplugged-note = Nicht angeschlossen · Wiedergabe über { $device }
speakers-system-default-self = Wiedergabe über { $device }: HushMic Speakers ist die Systemausgabe
speakers-delay = Der Ton kommt etwa 90 ms später an als ohne Bereinigung.
speakers-cleaning = Bereinigung
speakers-strength-applies = Gilt, sobald die Lautsprecher-Bereinigung eingeschaltet ist.
speakers-strength-hushmic-off = HushMic ist aus. Das hier gilt, sobald Sie es einschalten.
speakers-strength-starting = Gilt, sobald die Lautsprecher-Bereinigung gestartet ist.
speakers-strength-down = Gilt, sobald die Lautsprecher-Bereinigung wieder läuft.
speakers-playing-one = { $app } spielt hier Ton ab.
speakers-playing-anon = Eine App spielt hier Ton ab.
speakers-playing-two = { $app1 } und { $app2 } spielen hier Ton ab.
speakers-playing-many = { $count } Apps spielen hier Ton ab.
speakers-playing-none = Noch spielt hier keine App Ton ab.
speakers-playing-all = Spielen hier Ton ab: { $apps }
speakers-holding-lead = Das Original wird abgespielt, ohne Bereinigung.
speakers-down-lead = HushMic Speakers kann nicht starten.
speakers-unplugged-lead = { $output } ist nicht angeschlossen.
speakers-unplugged-body = Bis es wieder da ist, läuft der Ton über { $device }.
speakers-choose-output = Ausgabe wählen
speakers-left-lead = { $app } nutzt HushMic Speakers seit dem Neustart nicht mehr.
speakers-left-body = Wählen Sie in der App noch einmal „HushMic Speakers“.
speakers-busy-lead = Ihr Computer ist für die Lautsprecher-Bereinigung zu stark ausgelastet.
speakers-busy-body = Der Ton wird vorerst unverändert abgespielt.
speakers-default-lead = HushMic Speakers ist Ihre Systemausgabe.
speakers-default-body = Alles, was Sie hören, wird bereinigt und kommt etwa 90 ms später an, auch Spiele und Musik.
files-title-empty = Eine Datei bereinigen.
files-title-quitting = { $count ->
    [0] HushMic wird beendet.
    [one] Noch 1 Datei, dann wird HushMic beendet.
   *[other] Noch { $count } Dateien, dann wird HushMic beendet.
}
files-quit-cancel = Abbrechen
files-title-drag = Zum Bereinigen hier ablegen.
files-title-format = HushMic kann keine .{ $ext }-Dateien öffnen.
files-help-format = Die meisten anderen Audio- und Videodateien funktionieren.
files-title-no-space = Auf dem Datenträger ist nicht genug Platz.
files-help-no-space = Geben Sie Speicherplatz frei oder speichern Sie die Datei woanders.
files-title-moved = { $name } wurde verschoben.
files-help-moved = Die Datei wurde während der Bereinigung verschoben. Es wurde nichts geschrieben.
files-help-moved-save = Die Datei wurde vor dem Speichern verschoben. Es wurde nichts geschrieben.
files-title-no-write = In { $folder } kann HushMic nicht schreiben.
files-help-no-write = Die Datei wurde nicht gespeichert. Wählen Sie einen anderen Ordner oder geben Sie diesen zum Schreiben frei.
files-title-save-encode = Die { $format }-Datei konnte nicht geschrieben werden.
files-help-save-encode-why = ffmpeg: { $why }. Es wurde nichts gespeichert.
files-help-save-encode = ffmpeg konnte dieses Format nicht schreiben. Es wurde nichts gespeichert.
files-help-save-again = Es wurde nichts gespeichert. Speichern Sie noch einmal.
files-title-save-read = Das Original konnte nicht gelesen werden.
files-help-save-read = { $name } konnte zum Speichern nicht noch einmal gelesen werden. Prüfen Sie, ob sich die Datei in einer anderen App öffnen lässt.
files-title-save-failed = { $name } konnte nicht gespeichert werden.
files-help-save-failed = { $why }. Es wurde nichts gespeichert. Speichern Sie noch einmal.
files-title-incomplete = { $name } ist unvollständig.
files-help-incomplete = Diese Datei ist unvollständig (wahrscheinlich wurde die Aufnahme abgebrochen). HushMic kann sie nicht lesen.
files-row-incomplete = Unvollständig
files-title-not-media = Keine Aufnahme: { $name }
files-title-broken = Diese Datei lässt sich nicht lesen.
files-help-broken = Sie ist vielleicht beschädigt oder unvollständig.
files-row-broken = Nicht lesbar
files-help-not-media = Das ist keine Audio- oder Videodatei.
files-row-not-media = Weder Audio noch Video
files-title-empty-file = { $name } ist leer.
files-help-empty = Die Datei hat keinen Inhalt (0 Byte).
files-title-unreadable = HushMic kann { $name } nicht lesen.
files-help-unreadable = Prüfen Sie, ob eine andere App die Datei öffnet, und wählen Sie sie dann noch einmal.
files-title-no-sound = Dieses Video hat keine Tonspur.
files-help-no-sound = Es gibt darin nichts zu bereinigen.
files-title-silent = In dieser Datei ist kein Ton.
files-help-silent = Sie ist von Anfang bis Ende still.
files-title-engine = Die Bereinigung ist nicht gestartet.
files-help-engine = Es wurde nichts geschrieben. Versuchen Sie es gleich noch einmal.
files-title-engine-files = Ein Teil von HushMic fehlt oder ist beschädigt.
files-help-engine-files = Es wurde nichts geschrieben. Installieren Sie HushMic neu und versuchen Sie es noch einmal.
files-title-processor-win = HushMic läuft auf diesem Prozessor nicht.
files-help-processor-win = Das Modell von HushMic braucht die Befehlssätze AVX2 und FMA.
files-title-engine-files-win = Ein Teil von HushMic fehlt oder ist beschädigt.
files-help-engine-files-win = Es wurde nichts geschrieben. Installieren Sie HushMic neu und versuchen Sie es noch einmal.
files-title-stopped = Die Bereinigung ist vor dem Ende abgebrochen.
files-help-stopped = Es wurde nichts geschrieben. Versuchen Sie es noch einmal.
files-help-stopped-again = Sie ist wieder abgebrochen. Starten Sie HushMic neu und versuchen Sie es dann noch einmal.
files-title-cache = Zum Bereinigen dieser Datei müssen etwa { $gb } GB frei sein.
files-help-cache = Der Platz wird gebraucht, solange die Datei geöffnet ist. Geben Sie Speicherplatz frei und versuchen Sie es dann noch einmal.
files-title-damaged = { $name } ist teilweise beschädigt.
files-help-damaged = HushMic kann die Aufnahme bis { $time } bereinigen.
files-try-again = Erneut versuchen
files-clean-first = Bis { $time } bereinigen
files-title-original = Sie hören das Original.
files-title-original-on = Das Original ist eingeschaltet.
files-title-caught-up = Wird weiter bereinigt…
files-title-caught-up-stalled = Wartet auf die Bereinigung.
files-title-playing = Sie hören HushMic.
files-title-saved = { $name } gespeichert.
files-title-saved-at = { $name } wurde mit „{ $strength }“ gespeichert.
files-title-saved-folder-gone = Ordner nicht mehr da, neben dem Original gespeichert.
files-title-saved-folder-silent = Ordner nicht erreichbar, neben dem Original gespeichert.
files-title-saved-in = In { $folder } gespeichert.
files-title-cleaned = { $name } ist bereinigt.
files-save-tip = Speichern als { $name }
files-save-at-tip = Mit „{ $strength }“ speichern als { $name }
files-title-cleaning = { $name } wird bereinigt.
files-title-waiting = { $name } wartet.
files-title-waiting-for = { $name } wartet auf { $other }.
files-picture = { $name }: oben das Original, darunter der bereinigte Ton.
files-lane-original = Original
files-lane-cleaned = Bereinigt
files-lane-original-empty = Ihre Aufnahme
files-lane-cleaned-empty = Dieselbe Aufnahme, ohne die Geräusche
files-time = { $at } / { $total }
files-choose = Dateien wählen…
files-play = Abspielen
files-pause = Pause
files-position = Position in der Datei
files-position-value = { $at } von { $total }
files-files = Dateien
files-bar-all = Alle Dateien
files-formats = Oder ziehen Sie sie hierher. Audio oder Video: WAV, MP3, M4A, FLAC, Opus, MP4, MKV und mehr.
files-add = Dateien hinzufügen…
files-remove = Entfernen
files-remove-name = { $name } entfernen
files-choose-again = Noch einmal wählen…
files-every-file = Für diese Datei und alle, die Sie danach hinzufügen.
files-strength-strong = Die meisten Geräusche sind weg. Für Dateien ist „Stark“ voreingestellt, damit der Raumklang bleibt.
files-strength-name = Stärke, für diese Datei und alle, die Sie danach hinzufügen
files-save = Speichern
files-save-name = { $name } speichern
files-save-all = Alle speichern
files-clear-all = Liste leeren
files-sub-quit = Dateien, die nicht gespeichert sind, werden neu bereinigt, wenn Sie sie wieder hinzufügen.
files-keep-cleaning = Weiter bereinigen
files-save-all-and-quit = Alle speichern und beenden
files-note-not-media = { $name } ist keine Audio- oder Videodatei.
files-note-not-media-two = { $a } und { $b } sind keine Audio- oder Videodateien.
files-note-not-media-many = { $names } und { $count ->
    [one] 1 weitere
   *[other] { $count } weitere
} sind keine Audio- oder Videodateien.
files-note-already = { $name } ist schon in der Liste.
files-note-already-many = { $count ->
    [one] 1 Datei ist schon in der Liste.
   *[other] { $count } Dateien sind schon in der Liste.
}
files-note-cleaned = { $name } ist wohl schon bereinigt. Die Datei wird noch einmal bereinigt.
files-note-empty-folder = In { $folder } sind keine Audio- oder Videodateien.
files-note-skipped-cleaned = { $name } ausgelassen: Es ist die bereinigte Kopie einer der abgelegten Dateien.
files-note-skipped-cleaned-many = { $count } bereinigte Kopien der abgelegten Dateien ausgelassen.
files-note-capped = Die ersten { $count } Dateien hinzugefügt.
files-cleared = { $count ->
    [one] 1 Datei entfernt
   *[other] { $count } Dateien entfernt
}
files-undo = Rückgängig
files-removed = { $name } entfernt
files-quit-unsaved = { $count ->
    [one] 1 bereinigte Datei ist nicht gespeichert.
   *[other] { $count } bereinigte Dateien sind nicht gespeichert.
}
files-ready-in = Noch { $time }
files-ready-under-a-minute = Noch unter 1 min
files-reduced-tip = Mit verringerter Qualität bereinigt. Installieren Sie ffmpeg für volle Qualität.
files-cleans-track = Bereinigt Tonspur { $n } von { $count }
files-cleans-track-titled = Bereinigt Tonspur { $n } von { $count } · { $title }
files-tracks-copied = Die anderen Tonspuren bleiben, wie sie sind.
files-track = Tonspur { $n }
files-track-titled = Tonspur { $n } · { $title }
files-track-change = Die Tonspur, die bereinigt wird
files-tracks-dropped = Nur die erste von { $count } Tonspuren bleibt erhalten. Installieren Sie ffmpeg, um alle zu behalten.
files-saving = Wird gespeichert
files-percent = { $n }{"\u2009"}%
files-about-minutes = etwa{"\u00A0"}{ $n }{"\u00A0"}min
files-saves-when-cleaned = Speichern folgt
files-cancel = Abbrechen
files-cancel-name = Speichern von { $name } abbrechen
files-show-in-folder = Im Ordner anzeigen
files-action-name = { $action }: { $name }
files-save-elsewhere = Woanders speichern…
files-choose-another-folder = Anderen Ordner wählen…
files-save-again = Erneut speichern
files-row-cleaning = Wird bereinigt
files-cleaning-left = Wird bereinigt… { $percent } · noch { $time }
files-cleaning-soon = Wird bereinigt… { $percent } · noch unter 1 min
files-cleaning-at = Wird bereinigt… { $percent }
files-paused-call = Pausiert bei { $percent } · geht nach Ihrem Anruf weiter
files-paused-at = Pausiert bei { $percent }
files-continues-after-call = Geht nach Ihrem Anruf weiter
files-waiting-play = Wartet bei { $percent } · zum Fortsetzen abspielen
files-waiting-at = Wartet bei { $percent }
files-play-to-continue = Zum Fortsetzen abspielen
files-row-cleaned-at = Bereinigt · { $strength }
files-row-saved-strength = Gespeichert · { $strength }
files-row-saved-as = Gespeichert als { $name }.
files-row-yielded = Pause wegen Anruf
files-paused-for = Pausiert, solange { $app } Ihr Mikrofon nutzt. Ihr{"\u00A0"}Anruf{"\u00A0"}geht{"\u00A0"}vor.
files-paused = Pausiert, solange eine App Ihr Mikrofon nutzt. Ihr{"\u00A0"}Anruf{"\u00A0"}geht{"\u00A0"}vor.
files-clean-anyway = Trotzdem bereinigen
files-row-waiting = Wartet
files-clean-next = Als Nächstes bereinigen
files-row-saved-at = Gespeichert mit „{ $strength }“
files-save-at = Mit „{ $strength }“ speichern
files-row-saves-now = Wird jetzt gespeichert
files-row-format = Dateityp nicht unterstützt
files-row-no-space = Kein Platz zum Speichern
files-row-moved = Datei wurde verschoben
files-row-moved-save = Datei wurde verschoben
files-row-no-write = Ordner nicht beschreibbar
files-row-save-encode = Fehler im { $format }-Encoder
files-row-save-read = Original nicht lesbar
files-row-save-failed = Nicht gespeichert
files-row-unreadable = Nicht lesbar
files-row-empty = Leere Datei
files-row-no-sound = Keine Tonspur
files-row-silent = Kein Ton
files-row-engine = Nicht gestartet
files-row-stopped = Vorzeitig abgebrochen
files-row-cache = { $gb } GB müssen frei sein
files-row-damaged = { $time } von { $length } lesbar
files-row-damaged-at = Beschädigt ab { $time }
sc-title = Tastenkürzel
sc-keys-kept = Ihr Desktop verwaltet die Tastenkürzel
sc-change = Tastenkürzel ändern
sc-setup = Tastenkürzel einrichten
sc-open-settings = Systemeinstellungen öffnen
sc-unavailable-title = Auf diesem Desktop können Apps keine Tastenkürzel einrichten.
sc-unavailable-body = Fügen Sie diese Befehle in Ihren Tastatureinstellungen als eigene Tastenkürzel hinzu.
sc-unavailable-hold = Für Push-to-Talk und Push-to-Mute müssen Drücken und Loslassen einer Taste getrennt belegt sein. Das können sway, i3 und andere Fenstermanager.
sc-hold-recipe = So belegen Sie Drücken und Loslassen
sc-toggle-mute = Stumm ein/aus
sc-toggle-mute-desc = Einmal drücken schaltet stumm, noch einmal drücken hebt die Stummschaltung auf.
sc-toggle-bypass = Rauschunterdrückung ein/aus
sc-toggle-bypass-desc = Einmal drücken, und Apps hören Ihr Mikrofon unbearbeitet. Noch einmal, und es wird wieder bereinigt.
sc-push-to-talk = Push-to-Talk
sc-push-to-talk-desc = Ihr Mikrofon ist nur an, solange Sie die Taste halten. Beim Loslassen wird es stumm.
sc-push-to-mute = Push-to-Mute
sc-push-to-mute-desc = Schaltet Ihr Mikrofon stumm, solange Sie die Taste halten, wie eine Räuspertaste.
sc-not-set = Nicht belegt
sc-not-reported = Von Ihrem Desktop nicht angezeigt
sc-not-reported-all = Ihr Desktop zeigt die belegten Tasten nicht an. Sie finden sie über „Tastenkürzel ändern“.
sc-on-press = Drücken
sc-on-release = Loslassen
sc-legend-held = Taste gehalten
sc-legend-clean = Apps hören Ihre bereinigte Stimme
sc-legend-raw = Unbearbeitet
sc-legend-silence = Stille
sc-legend-name = Legende: { $items }
sc-mute-note = „Stumm“ gilt nur für das HushMic-Mikrofon. Apps, die Ihr Mikrofon direkt nutzen, hören Ihre Stimme.
set-title = Einstellungen
set-general = Allgemein
set-autostart = HushMic beim Anmelden starten
set-notifications = Benachrichtigungen
set-notifications-cap = Wenn Sie etwas tun müssen und wenn Ihr Mikrofon wieder da ist.
set-apps = Apps
set-default-mic = HushMic als Standardmikrofon nutzen
set-default-mic-cap = Apps, die dem Systemstandard folgen, nutzen HushMic dann von selbst. Wählen Sie in anderen Apps das Mikrofon mit dem Namen HushMic.
set-default-released-title = HushMic ist nicht mehr das Standardmikrofon.
set-default-released-body = Apps nutzen jetzt direkt { $device }.
set-default-again = Wieder zum Standard machen
set-appearance = Darstellung
set-appearance-system = System
set-appearance-dark = Dunkel
set-appearance-light = Hell
set-sound = Rauschunterdrückung
set-model = Modell
set-model-cap = „Leicht“ fordert Ihren Prozessor weniger. Ist Ihr Computer ausgelastet, wechselt HushMic von selbst zu „Leicht“.
set-voice-hold = Bei meiner Stimme bleiben
set-voice-hold-cap = Blendet Stimmen aus, die weiter vom Mikrofon entfernt sind, auch in Ihren Sprechpausen. Personen neben Ihnen können leiser klingen.
set-gate = Noise Gate
set-gate-cap = Macht Ihre Sprechpausen völlig still. Für leise Geräusche, die selbst bei „Maximal“ bleiben, etwa Tippen.
set-gate-level = Still unter
set-gate-level-cap = Tippen Sie auf der Tastatur, ohne zu sprechen, und schieben Sie den Regler knapp hinter das Ende des Balkens. Sprechen Sie dann leise: Der Balken muss den Regler erreichen.
set-gate-db = { $db } dB
set-tray = Infobereich
set-tray-show = Symbol im Infobereich anzeigen
set-tray-show-cap = Gilt ab dem nächsten Start von HushMic.
set-tray-icon = Symbol
set-tray-icon-cap = „Automatisch“ nimmt unter KDE und GNOME das einfarbige Symbol, das sich der Farbe der Leiste anpasst, und sonst das farbige.
set-tray-icon-auto = Automatisch
set-tray-icon-color = Farbig
set-tray-icon-mono = Einfarbig
set-no-tray-title = Dieser Desktop hat keinen Infobereich.
set-no-tray-body = Unter GNOME fügt die Erweiterung „AppIndicator and KStatusNotifierItem Support“ einen hinzu. HushMic läuft auch ohne.
set-mics = Mikrofone
set-mics-cap = HushMic merkt sich Stärke, Modell und Noise Gate für jedes Mikrofon. Für alle ohne eigene Einstellungen gilt „Andere Mikrofone“.
set-mic-sound = { $strength } · { $model }
set-mic-sound-gate = { $sound } · Noise Gate { $level }
set-mic-custom = Eigene Stärke
set-mic-in-use = { $sound } · in Gebrauch
set-mic-reset = Zurücksetzen
set-mic-reset-name = Zurücksetzen: { $mic }
set-mics-others = Andere Mikrofone
set-files = Dateien
set-files-save = Bereinigte Dateien speichern
set-files-next = Neben dem Original
set-files-folder = In einem Ordner…
set-files-next-cap = Wenn Sie noch einmal mit anderer Stärke speichern, steht zum Beispiel „(cleaned,{"\u00A0"}Gentle)“ im Namen der Kopie.
set-files-choosing = Wählen Sie den Ordner im geöffneten Fenster.
set-files-change = Ändern…
set-files-change-name = Ordner für bereinigte Dateien ändern
set-files-sandbox-cap = Das Flatpak kann nur in einen Ordner speichern, den Sie auswählen (beim ersten Speichern werden Sie gefragt). Wählen Sie den Ordner der Aufnahmen, dann liegt jede Kopie neben ihrem Original.
set-files-unset = Noch nicht gewählt
set-files-choose = Wählen…
set-files-choose-folder = Ordner wählen…
set-files-choose-name = Ordner für bereinigte Dateien wählen
set-files-open-with-help = Ihr Dateimanager bietet für Audio- und Videodateien auch „Mit HushMic bereinigen“ an.
set-advanced = Erweitert
set-engine = Engine für das Modell
set-engine-cap = Womit HushMic sein Modell ausführt. „Automatisch“ belastet Ihren Prozessor am wenigsten. Wählen Sie ONNX Runtime nur, wenn „Automatisch“ Probleme macht: Es braucht mehr Rechenleistung. Beim Wechsel startet das Mikrofon kurz neu.
set-engine-auto = Automatisch
set-engine-onnx = ONNX Runtime
set-terminal = HushMic im Terminal nutzen
set-headless = Ohne Fenster ausführen
set-about = Info
set-version = Version { $version } · Rauschunterdrückung in Echtzeit für Linux
set-website = Website
set-report = Problem melden
set-licenses = Lizenzen
set-credits = Modell: DPDFNet · Schriften: Geist und Geist Mono (SIL Open Font License) · Symbole: Lucide (ISC) · Übersetzt auf Weblate
set-licenses-title = Lizenzen
set-licenses-close = Schließen
set-licenses-crates = Rust-Crates
set-licenses-source = Quellcode: { $url }
fr-steps-name = Schritt { $n } von { $total }: { $step }
fr-step-mic = Mikrofon
fr-step-hear = Anhören
fr-step-apps = In Apps nutzen
fr-skip = Überspringen
fr-back = Zurück
fr-files-only = Sie möchten nur Aufnahmen bereinigen?
fr-files-go = Zu „Dateien“
fr-continue = Weiter
fr-done = Fertig
fr-mic-title = Welches Mikrofon soll HushMic nutzen?
fr-mic-sub = Unter „Live“ können Sie es jederzeit ändern.
fr-mic-default-note = Folgt Ihren Soundeinstellungen. Zurzeit: { $device }
fr-mic-default-none = Folgt Ihren Soundeinstellungen.
fr-mic-usb = USB-Mikrofon
fr-mic-builtin = Das Mikrofon Ihres Computers
fr-mic-headset = Headset-Mikrofon
fr-mic-bluetooth = Bluetooth-Mikrofon
fr-mic-other = Mikrofon
fr-level = Pegel
fr-level-cap = Sprechen Sie: Der Balken bewegt sich, wenn dieses Mikrofon Sie hört.
fr-level-old = Den Pegel gibt es erst mit neueren PipeWire-Versionen. HushMic funktioniert auch so.
fr-engine-ready = HushMic ist im Hintergrund bereit.
fr-engine-starting = HushMic startet im Hintergrund…
fr-engine-off = HushMic ist aus. Im nächsten Schritt können Sie es einschalten.
fr-hear-title = Sprechen Sie, tippen Sie etwas, klopfen Sie auf den Tisch.
fr-hear-sub = Das hören Ihre Apps. Die Geräusche bleiben draußen.
fr-hear-bypass-sub = Ihr Mikrofon kommt unverändert an. Schalten Sie die Rauschunterdrückung ein, um den Unterschied zu hören.
fr-hear-unfiltered-sub = Ihr Computer ist ausgelastet, deshalb ist die Rauschunterdrückung vorübergehend pausiert. Sie kommt von selbst zurück.
fr-hear-muted-title = HushMic ist stumm.
fr-hear-muted-sub = Heben Sie die Stummschaltung auf, um den Unterschied zu hören.
fr-hear-off-sub = Schalten Sie es ein, um den Unterschied zu hören.
fr-hear-pic = Ihre Stimme kommt bei Ihren Apps an, die Hintergrundgeräusche bleiben zurück.
fr-hear-play = Die letzten 10 Sekunden abspielen
fr-hear-later-live = Später können Sie unter „Live“ die letzten 10 Sekunden abspielen und an derselben Stelle zum Original wechseln.
fr-apps-title = Nutzen Sie HushMic in Ihren Apps.
fr-apps-sub = Öffnen Sie in Zoom, Google Meet, Teams oder einer anderen App die Audioeinstellungen und wählen Sie HushMic als Mikrofon.
fr-apps-example = Zoom · Audio
fr-apps-example-cap = In Zoom sieht das so aus.
fr-apps-example-name = In Zoom sieht das so aus: Mikrofon, HushMic.
fr-apps-default-cap = Schalten Sie das ein, wenn Sie nicht sicher sind. Zoom, Meet und Teams nutzen HushMic dann automatisch.
fr-apps-waiting = Wartet, bis eine App HushMic nutzt…
fr-apps-using = { $app } nutzt HushMic.
fr-apps-using-anon = Eine App nutzt HushMic.

## Windows: what only Windows has, and what the texts above get wrong there

way-usb-win = HushMic-Mikrofon (empfohlen)
way-cable-win = VB-CABLE
way-cable-missing-win = VB-CABLE ist nicht installiert.
way-cable-missing-body-win = Dieses virtuelle Kabel bringt Ihre Stimme zu Ihren Apps. Laden Sie es herunter, entpacken Sie es und führen Sie VBCABLE_Setup_x64 als Administrator aus. HushMic macht dann von selbst weiter. Der Neustart, den das Setup verlangt, kann warten.
way-cable-get-win = VB-CABLE herunterladen
way-cable-bundled-body-win = Dieses virtuelle Kabel bringt Ihre Stimme zu Ihren Apps. Wählen Sie „Ja“, wenn Windows Sie um Erlaubnis bittet. HushMic macht dann von selbst weiter.
way-cable-install-win = VB-CABLE installieren
way-cable-old-win = VB-CABLE { $version } ist zu alt.
way-cable-old-body-win = Versionen vor 3.5.2.0 haben eine Sicherheitslücke. Laden Sie die neue herunter, entpacken Sie sie und führen Sie VBCABLE_Setup_x64 als Administrator aus.
way-cable-get-new-win = Neue Version herunterladen
way-cable-old-bundled-body-win = Versionen vor 3.5.2.0 haben eine Sicherheitslücke. HushMic hat eine neuere mitgebracht.
way-cable-install-new-win = Neue Version installieren
way-cable-off-win = VB-CABLE ist in Windows deaktiviert.
way-cable-off-body-win = HushMic kann es aktivieren. Hilft das nicht, aktivieren Sie „VB-Audio Virtual Cable“ im Geräte-Manager.
way-cable-switch-on-win = VB-CABLE aktivieren
way-cable-taken-win = { $app } nutzt VB-CABLE exklusiv.
way-cable-taken-anon-win = Eine andere App nutzt VB-CABLE exklusiv.
way-cable-taken-body-win = Schließen Sie die App oder wählen Sie dort eine andere Ausgabe. HushMic macht dann von selbst weiter.
way-cable-shared-win = { $app } spielt auch Ton über VB-CABLE ab.
way-cable-shared-anon-win = Eine andere App spielt auch Ton über VB-CABLE ab.
way-cable-shared-body-win = Wenn Sie Ihren Bildschirm mit Ton teilen, ist Ihre Stimme auch darüber zu hören, selbst wenn Sie im Anruf stumm sind.
way-cable-refused-win = Windows gibt HushMic keinen exklusiven Zugriff auf VB-CABLE.
way-cable-refused-body-win = Wenn Sie Ihren Bildschirm mit Ton teilen, ist Ihre Stimme auch darüber zu hören, selbst wenn Sie im Anruf stumm sind. Um das zu ändern, öffnen Sie in Windows Einstellungen › System › Sound › Weitere Soundeinstellungen › CABLE Input › Eigenschaften › Erweitert und schalten Sie „Anwendungen haben alleinige Kontrolle über das Gerät“ ein.
way-usb-missing-win = Das HushMic-Mikrofon ist noch nicht installiert.
way-usb-missing-body-win = Wählen Sie „Ja“, wenn Windows Sie um Erlaubnis bittet. HushMic macht dann von selbst weiter.
way-usb-install-win = Mikrofon installieren
way-usb-old-win = Der Treiber des HushMic-Mikrofons ist zu alt.
way-usb-old-body-win = Ein anderes Programm hat ihn mitgebracht (usbip-win2 { $version }). Aktualisieren Sie dieses Programm oder nutzen Sie VB-CABLE.
way-usb-new-win = Der Treiber des HushMic-Mikrofons ist zu neu für diese Version von HushMic.
way-usb-new-body-win = Ein anderes Programm hat ihn mitgebracht (usbip-win2 { $version }). Suchen Sie nach einer neuen Version von HushMic oder nutzen Sie stattdessen VB-CABLE.
way-use-cable-win = VB-CABLE nutzen
way-usb-off-win = Der Treiber des HushMic-Mikrofons ist in Windows deaktiviert.
way-usb-off-body-win = Aktivieren Sie „USBip 3.X Emulated Host Controller“ im Geräte-Manager.
way-usb-mic-off-win = Das HushMic-Mikrofon ist in Windows deaktiviert.
way-usb-mic-off-body-win = Öffnen Sie „Mikrofon (HushMic)“ in den Soundeinstellungen und wählen Sie „Zulassen“.
way-sound-settings-win = Soundeinstellungen öffnen
way-cable-stuck-win = Windows kann VB-CABLE nicht starten.
way-usb-stuck-win = Windows kann den Treiber des HushMic-Mikrofons nicht starten.
way-stuck-body-win = Starten Sie Windows neu. Hilft das nicht, installieren Sie den Treiber neu. Der Geräte-Manager meldet Code{"\u00A0"}{ $problem }.
way-cable-setup-win = VB-CABLE wird installiert…
way-usb-setup-win = Das HushMic-Mikrofon wird installiert…
way-setup-body-win = Wählen Sie „Ja“, wenn Windows Sie um Erlaubnis bittet. HushMic macht dann von selbst weiter.
way-cable-removal-win = VB-CABLE wird entfernt…
way-usb-removal-win = Das HushMic-Mikrofon wird entfernt…
way-removal-body-win = Wählen Sie „Ja“, wenn Windows Sie um Erlaubnis bittet.
way-restart-win = Starten Sie Windows neu, um den Vorgang abzuschließen.
way-restart-cable-body-win = VB-CABLE geht erst danach.
way-restart-usb-body-win = Vor dem Neustart geht das HushMic-Mikrofon nicht.
way-declined-body-win = Windows hat keine Erlaubnis bekommen. Versuchen Sie es noch einmal und wählen Sie „Ja“.
way-cable-wrong-body-win = Die Dateien tragen nicht die Signatur des Herstellers. Deshalb hat HushMic sie nicht ausgeführt. Laden Sie VB-CABLE beim Hersteller herunter.
way-usb-wrong-body-win = Die Dateien tragen nicht die Signatur des Herstellers. Deshalb hat HushMic sie nicht installiert. Laden Sie HushMic neu herunter und installieren Sie es.
way-get-hushmic-win = HushMic herunterladen
way-setup-failed-body-win = Das Setup ist fertig, aber das Gerät ist nicht da. Starten Sie Windows neu und versuchen Sie es dann noch einmal.
way-setup-failed-old-body-win = Das Setup ist fertig, aber die alte Version ist noch da. Starten Sie Windows neu und versuchen Sie es dann noch einmal.
way-setup-failed-stuck-body-win = Das Setup ist fertig, aber es hat nicht geholfen. Starten Sie Windows neu und versuchen Sie es dann noch einmal.
way-cable-broken-win = HushMic kann keinen Ton über VB-CABLE abspielen.
way-usb-broken-win = Das HushMic-Mikrofon startet nicht.
way-broken-body-win = HushMic versucht es weiter. Die Diagnose zeigt, woran{"\u00A0"}es{"\u00A0"}liegt.
live-title-unheard-win = Ihre Apps hören HushMic nicht.
live-pic-stopped-win = HushMic bekommt keinen Ton von Ihrem Mikrofon.
live-sound-gone-win = HushMic erreicht den Audiodienst von Windows nicht.
live-sound-gone-body-win = Es macht von selbst weiter, sobald der Dienst wieder läuft. Dauert das lange, starten Sie Windows neu.
mic-st-sound-gone-win = Abspielen geht wieder, sobald der Audiodienst von Windows zurück ist.
mic-st-down-win = Abspielen geht wieder, sobald HushMic Ihr Mikrofon hört.
live-down-title-win = Die HushMic-Engine läuft nicht.
live-engine-body-win = HushMic versucht es weiter. Eine Neuinstallation kann helfen.
live-flapping-lead-win = HushMic startet seine Engine immer wieder neu.
live-processor-win = HushMic läuft auf diesem Prozessor nicht.
live-processor-body-win = Das Modell von HushMic braucht die Befehlssätze AVX2{"\u00A0"}und{"\u00A0"}FMA.
live-mic-denied-win = Windows lässt HushMic das Mikrofon nicht nutzen.
live-mic-denied-body-win = Aktivieren Sie in den Einstellungen von Windows „Mikrofonzugriff“, „Apps den Zugriff auf Ihr Mikrofon erlauben“ und „Zulassen, dass Desktop-Apps auf Ihr Mikrofon zugreifen“.
live-mic-denied-open-win = Datenschutzeinstellungen öffnen
live-mic-taken-win = { $app } nutzt { $mic } exklusiv.
live-mic-taken-anon-win = Eine andere App nutzt { $mic } exklusiv.
live-mic-taken-body-win = Schließen Sie die App oder wählen Sie ein anderes Mikrofon. HushMic macht dann von selbst weiter.
live-mic-none-win = HushMic findet kein Mikrofon.
live-mic-none-body-win = Schließen Sie eines an. HushMic macht dann von selbst weiter.
live-mic-failed-win = HushMic kann { $mic } nicht nutzen.
live-mic-failed-body-win = Ziehen Sie es ab und schließen Sie es wieder an, oder wählen Sie ein anderes Mikrofon.
quit-ask-body-win = { $count ->
    [one] Die App hört dann nichts von Ihnen, bis HushMic wieder läuft.
   *[other] Die Apps hören dann nichts von Ihnen, bis HushMic wieder läuft.
}
off-ask-body-win = { $count ->
    [one] Die App hört dann nichts von Ihnen, bis HushMic wieder eingeschaltet ist.
   *[other] Die Apps hören dann nichts von Ihnen, bis HushMic wieder eingeschaltet ist.
}
quit-ask-usb-body-win = { $count ->
    [one] Beim Beenden verschwindet das HushMic-Mikrofon. Die App hört dann nichts oder ein anderes Mikrofon, mit allen Geräuschen.
   *[other] Beim Beenden verschwindet das HushMic-Mikrofon. Die Apps hören dann nichts oder ein anderes Mikrofon, mit allen Geräuschen.
}
off-ask-usb-body-win = { $count ->
    [one] Beim Ausschalten verschwindet das HushMic-Mikrofon. Die App hört dann nichts oder ein anderes Mikrofon, mit allen Geräuschen.
   *[other] Beim Ausschalten verschwindet das HushMic-Mikrofon. Die Apps hören dann nichts oder ein anderes Mikrofon, mit allen Geräuschen.
}
fr-mic-input-win = Der Audioeingang Ihres Computers
fr-apps-sub-win = Öffnen Sie in Zoom, Google Meet, Teams oder einer anderen App die Audioeinstellungen und wählen Sie „{ $device }“ als Mikrofon.
fr-apps-example-name-win = In Zoom sieht das so aus: Mikrofon, { $device }.
fr-apps-waiting-cable-win = Wartet auf VB-CABLE…
sc-key-win = { $key ->
    [Ctrl] Strg
    [Shift] Umschalt
    [Space] Leertaste
    [Enter] Eingabe
    [Backspace] Rücktaste
    [Insert] Einfg
    [Delete] Entf
    [Home] Pos1
    [End] Ende
    [PageUp] Bild auf
    [PageDown] Bild ab
    [Left] Pfeil links
    [Up] Pfeil hoch
    [Right] Pfeil rechts
    [Down] Pfeil runter
    [PrintScreen] Druck
    [ScrollLock] Rollen
    [NumLock] Num
    [Menu] Menü
    [Comma] Komma
    [Period] Punkt
    [Num0] Num 0
    [Num1] Num 1
    [Num2] Num 2
    [Num3] Num 3
    [Num4] Num 4
    [Num5] Num 5
    [Num6] Num 6
    [Num7] Num 7
    [Num8] Num 8
    [Num9] Num 9
    [NumPlus] Num Plus
    [NumMinus] Num Minus
    [NumMultiply] Num Mal
    [NumDivide] Num Geteilt
    [NumDecimal] Num Komma
    [BrowserBack] Browser zurück
    [BrowserForward] Browser vor
    [BrowserRefresh] Browser aktualisieren
    [BrowserSearch] Browser-Suche
    [BrowserHome] Browser-Startseite
    [VolumeMute] Ton aus
    [VolumeDown] Leiser
    [VolumeUp] Lauter
    [MediaNext] Nächster Titel
    [MediaPrevious] Vorheriger Titel
    [MediaStop] Stopp
    [MediaPlay] Wiedergabe
    [LaunchMail] E-Mail
    [LaunchMedia] Medien
    [LaunchApp1] App 1
    [LaunchApp2] App 2
   *[other] { $key }
}
sc-set-win = Taste festlegen
sc-set-name-win = Taste festlegen für „{ $action }“
sc-change-win = Ändern
sc-change-name-win = Ändern: Taste für „{ $action }“
sc-remove-win = Entfernen
sc-remove-name-win = Entfernen: Taste für „{ $action }“
sc-recording-win = Drücken Sie die Tasten
sc-recording-name-win = Drücken Sie die Tasten für „{ $action }“. Esc bricht ab.
sc-cancel-win = Abbrechen
sc-recording-note-win = Solange HushMic läuft, kann keine andere App diese Tasten nutzen.
sc-taken-win = Eine andere App nutzt { $keys } schon. Wählen Sie andere Tasten.
sc-doubled-win = { $keys } ist schon mit „{ $action }“ belegt.
sc-not-allowed-win = Nehmen Sie Strg, Alt oder die Windows-Taste dazu. Allein gehen Tasten wie Rollen oder F13.
sc-types-win = { $keys } schreibt auf Ihrer Tastatur { $char }. Wählen Sie andere Tasten.
sc-unknown-win = Diese Taste kann HushMic nicht nutzen. Wählen Sie eine andere.
sc-no-hold-win = Die Pause-Taste lässt sich nicht gedrückt halten. Wählen Sie eine andere.
sc-admin-note-win = Ist ein Fenster im Vordergrund, das als Administrator läuft, erkennt HushMic nur Tasten mit Strg, Alt oder der Windows-Taste. Das Loslassen erkennt es dort nicht: Push-to-Talk geht nicht, und bei Push-to-Mute bleiben Sie stumm, bis Sie die Taste noch einmal drücken.
sc-mute-note-win = „Stumm“ gilt nur für { $device }. Apps, die Ihr Mikrofon direkt nutzen, hören Ihre Stimme.
set-autostart-win = HushMic beim Anmelden starten
set-autostart-blocked-win = Windows verhindert den Autostart von HushMic.
set-autostart-blocked-body-win = Schalten Sie HushMic unter Einstellungen › Apps › Autostart ein.
set-autostart-open-win = Autostart-Einstellungen öffnen
set-way-win = Mikrofon für Ihre Apps
set-way-cap-win = Wählen Sie in Ihren Apps „{ $device }“ als Mikrofon.
set-way-usb-cap-win = Ihre Apps sehen ein Mikrofon namens HushMic.
set-way-usb-how-win = Installation mit einem Klick.
set-way-cable-cap-win = Falls das HushMic-Mikrofon auf Ihrem PC nicht funktioniert.
set-way-cable-how-win = Installation von Hand.
way-st-ready-win = Installiert
way-st-missing-win = Nicht installiert
way-st-setup-win = Wird installiert…
way-st-removal-win = Wird entfernt…
way-st-restart-win = Neustart nötig
way-st-old-win = Zu alt
way-st-new-win = Zu neu
way-st-off-win = Deaktiviert
way-st-stuck-win = Startet nicht
set-cable-shared-win = VB-CABLE für den Ton anderer Apps offen lassen
set-cable-shared-cap-win = Für Musik oder ein Soundboard, das auch VB-CABLE nutzt. Ihre Stimme kommt dann etwas später an. Wenn Sie Ihren Bildschirm mit Ton teilen, ist sie auch darüber zu hören, selbst wenn Sie im Anruf stumm sind.
set-raw-win = Mikrofon ohne die Effekte von Windows nutzen
set-raw-cap-win = Treiber können Ihre Stimme verändern, bevor HushMic sie hört. Schalten Sie das ein, wenn sie dünn klingt oder Wörter fehlen. Gilt für das gerade genutzte Mikrofon.
set-mic-sound-raw-win = { $sound } · Ohne Effekte
set-mics-cap-win = HushMic merkt sich Stärke, Modell und Noise Gate für jedes Mikrofon, und ob es ohne Effekte genutzt wird. Für alle ohne eigene Einstellungen gilt „Andere Mikrofone“.
set-tray-icon-cap-win = „Automatisch“ nimmt bei dunkler Taskleiste das farbige Symbol, bei heller das einfarbige.
set-files-open-with-help-win = Der Explorer bietet HushMic für Audio- und Videodateien auch unter „Öffnen mit“ an.
files-reduced-tip-win = Mit verringerter Qualität bereinigt. Für volle Qualität installieren Sie ffmpeg (winget install Gyan.FFmpeg) und fügen Sie die Datei noch einmal hinzu.
files-sound-only-win = Von diesem Video wird nur der Ton gespeichert, nicht das Bild. Um das Bild zu behalten, installieren Sie ffmpeg (winget install Gyan.FFmpeg) und fügen Sie die Datei noch einmal hinzu.
files-sound-only-tracks-win = Gespeichert wird nur die erste von { $count } Tonspuren, ohne das Bild. Um alles zu behalten, installieren Sie ffmpeg (winget install Gyan.FFmpeg) und fügen Sie die Datei noch einmal hinzu.
files-tracks-dropped-win = Nur die erste von { $count } Tonspuren bleibt erhalten. Um alle zu behalten, installieren Sie ffmpeg (winget install Gyan.FFmpeg) und fügen Sie die Datei noch einmal hinzu.
set-version-win = Version { $version } · Rauschunterdrückung in Echtzeit für Windows (Beta)
set-credits-cable-win = VB-CABLE is a donationware, all participations are welcome. The origin of VB-CABLE : www.vb-cable.com.
set-credits-usbip-win = Treiber des HushMic-Mikrofons: usbip-win2 (BSD 2-Clause)
notify-closed-body-win = Sie öffnen es wieder über den Infobereich oder das Startmenü.
notify-closed-body-tray-win = Sie öffnen es wieder über den Infobereich.

## Desktop notifications

notify-mictest-title = Mikrofontest
notify-mictest-failed-title = Mikrofontest fehlgeschlagen
notify-mictest-recording-body = HushMic nimmt { $secs } Sekunden auf. Sprechen Sie in Ihr Mikrofon…
notify-mictest-playing-raw-body = Die unbearbeitete Aufnahme wird abgespielt (ohne HushMic)…
notify-mictest-playing-clean-body = Die bereinigte Aufnahme wird abgespielt (was Ihre Apps hören)…
notify-mictest-finished-body = Mikrofontest beendet. Beim zweiten Mal sollten deutlich weniger Hintergrundgeräusche zu hören gewesen sein.
notify-mictest-cancelled-body = Abgebrochen: Die Audioeinstellungen haben sich während des Tests geändert.
notify-mictest-blocked-running = Es läuft schon ein Mikrofontest.
notify-mictest-blocked-disabled = Schalten Sie zuerst die Rauschunterdrückung ein. Der Test vergleicht das unbearbeitete Mikrofon mit dem, was HushMic daraus macht.
notify-mictest-blocked-no-node = Das HushMic-Mikrofon ist noch nicht bereit. Versuchen Sie es in ein paar Sekunden noch einmal.
notify-mictest-blocked-no-probe = HushMic konnte die Mikrofone nicht bei PipeWire abfragen. Läuft PipeWire?
notify-no-feeder-body = Das Mikrofon, das HushMic bereinigt, wurde nicht gefunden.
notify-window-failed-body = HushMic konnte sein Fenster auf diesem Bildschirm nicht öffnen.
notify-window-failed-miccheck = Ohne Fenster testen Sie Ihr Mikrofon mit: hushmic miccheck
notify-no-tray-title = HushMic läuft ohne Symbol im Infobereich
notify-no-tray-body = Es wurde kein Infobereich gefunden. Starten Sie HushMic noch einmal, um sein Fenster zu öffnen, oder nutzen Sie im Terminal hushmic status, mode und config. Unter GNOME fügt die Erweiterung „AppIndicator and KStatusNotifierItem Support“ einen Infobereich hinzu.
notify-chain-failed-summary = HushMic konnte sein Mikrofon nicht starten
notify-old-pipewire-title = HushMic läuft auf diesem System nicht als Flatpak
notify-chain-stuck-summary = HushMic verliert sein Mikrofon immer wieder
notify-chain-stuck-body = Es lässt sich nicht neu einrichten. Läuft PipeWire? `hushmic --doctor` zeigt im Terminal mehr.
notify-chain-flapping-summary = HushMic startet sein Mikrofon immer wieder neu
notify-chain-flapping-body = Es ist in den letzten Minuten mehrmals ausgefallen und wurde neu eingerichtet. Vielleicht läuft das Soundsystem nicht stabil. `hushmic --doctor` zeigt im Terminal mehr.
notify-running-again-summary = HushMic läuft wieder
notify-running-again-body = Sein Mikrofon ist wieder da.
notify-speakers-failed-summary = HushMic konnte HushMic Speakers nicht starten
notify-speakers-failed-body = Der Start schlägt immer wieder fehl. `hushmic --doctor` zeigt mehr.
notify-speakers-running-again-summary = HushMic Speakers läuft wieder
notify-speakers-running-again-body = Was Sie hören, wird wieder bereinigt.
notify-direct-off-summary = HushMic ist aus
notify-direct-quit-summary = HushMic ist beendet
notify-direct-body = { $count ->
    [one] { $apps } hört { $mic } jetzt direkt, ohne Rauschunterdrückung.
   *[other] { $apps } hören { $mic } jetzt direkt, ohne Rauschunterdrückung.
}
notify-turn-on = Einschalten
notify-use-mic = { $mic } nutzen
notify-open-hushmic = HushMic öffnen
notify-apps-two = { $app1 } und { $app2 }
notify-apps-many = { $count } Apps
notify-your-mic = Ihr Mikrofon
notify-mic-stuck-summary = HushMic bekommt keine Verbindung zu Ihrem Mikrofon
notify-mic-stuck-body = PipeWire verbindet dieses Mikrofon nicht mit HushMic, auch nach drei Versuchen nicht. Ziehen Sie es ab und schließen Sie es wieder an, oder wählen Sie im Fenster von HushMic ein anderes Mikrofon.
notify-reroute-summary = Eine andere App übernimmt Ihr Mikrofon
notify-reroute-body = Ein laufendes Audioprogramm (EasyEffects?) leitet den Eingang von HushMic immer wieder auf sich um. Schalten Sie in EasyEffects „Alle Eingänge verarbeiten“ aus (oder schließen Sie hushmic_input dort aus) und starten Sie HushMic dann neu.
notify-default-released-summary = HushMic ist nicht mehr das Standardmikrofon
notify-default-released-open = Apps nutzen jetzt direkt { $device }. Öffnen Sie in HushMic Einstellungen{"\u00A0"}› Apps, um HushMic wieder zum Standard zu machen.
notify-mic-fallback-body = { $mic } wurde getrennt. Vorerst springt { $standin } ein.
notify-mic-return-body = HushMic nutzt wieder { $mic }. Zuvor war { $standin } eingesprungen.
notify-default-switched-body = HushMic bereinigt jetzt { $new }, das neue Standardmikrofon (vorher { $old }).
notify-system-default = der Systemstandard
notify-shortcuts-title = Tastenkürzel von HushMic
notify-shortcuts-body = HushMic kann die Tastenkürzel auf diesem Desktop nicht öffnen. Suchen Sie in den Tastatureinstellungen Ihres Systems nach HushMic, um sie zu ändern.
notify-closed-summary = HushMic läuft weiter
notify-closed-body = Sie öffnen es wieder über den Infobereich oder Ihr App-Menü.
notify-settings-unsaved-summary = HushMic konnte Ihre Einstellungen nicht speichern
notify-files-ready = { $count ->
    [one] 1 Aufnahme ist fertig.
   *[other] { $count } Aufnahmen sind fertig.
}
notify-files-ready-body = { $count ->
    [one] Sie ist noch nicht gespeichert.
   *[other] Sie sind noch nicht gespeichert.
}
notify-files-save = Speichern
notify-files-save-all = Alle speichern
notify-files-saved = { $count ->
    [one] 1 Aufnahme gespeichert.
   *[other] { $count } Aufnahmen gespeichert.
}
notify-files-not-saved = { $count ->
    [one] 1 Aufnahme wurde nicht gespeichert.
   *[other] { $count } Aufnahmen wurden nicht gespeichert.
}
notify-files-show = Anzeigen
notify-files-saved-next = { $count ->
    [one] Neben dem Original gespeichert.
   *[other] Neben den Originalen gespeichert.
}
notify-files-saved-in = In { $folder } gespeichert.
notify-files-show-in-folder = Im Ordner anzeigen
files-chooser-recordings = Aufnahmen
files-chooser-all = Alle Dateien
files-choose-folder = Ordner für bereinigte Dateien wählen
notify-autostart-denied-title = Der Autostart wurde nicht erlaubt
notify-autostart-denied-body = Der Desktop hat den Autostart von HushMic abgelehnt. In den Systemeinstellungen können Sie ihn unter den App-Berechtigungen oder Hintergrund-Apps erlauben.

## Windows: HushMic's setup and its uninstaller

setup-update = Das Setup ersetzt HushMic { $installed } durch Version { $version }. Ihre Einstellungen bleiben, wie sie sind.
setup-start = HushMic starten
setup-old-windows = HushMic braucht Windows 11, Version 24H2 oder neuer. Auf diesem PC läuft eine ältere Version von Windows.
setup-other-processor = HushMic läuft auf diesem PC nicht. Es braucht einen Prozessor von Intel oder AMD (x64).
setup-old-processor = HushMic läuft auf diesem PC nicht. Es braucht einen Prozessor mit AVX2.
setup-other-user = Das Setup läuft als { $user } und würde HushMic für diesen Benutzer installieren. Angemeldet sind Sie als { $me }: Starten Sie das Setup ohne Administratorrechte.
setup-folder = Das Setup kann nicht in { $folder } schreiben.
setup-own-folder = In { $folder } legt HushMic eigene Dateien ab. Wählen Sie für das Programm einen anderen Ordner.
setup-files = HushMic bereinigt noch Dateien, oder bereinigte Dateien sind noch nicht gespeichert. HushMic trotzdem beenden? Ihre Originale bleiben, aber was nicht gespeichert ist, geht verloren.
setup-running = HushMic läuft noch. Mit „OK“ wird es beendet.
setup-in-use = Ein anderes Programm benutzt Dateien von HushMic. Schließen Sie es und wählen Sie dann „Wiederholen“.
setup-blocked = HushMic ist installiert, aber Windows hat es nicht starten lassen. Vielleicht hat es ein Virenscanner oder eine Regel auf diesem PC blockiert.
setup-remove-settings = Auch meine Einstellungen löschen
setup-remove-usb = Auch den Treiber des HushMic-Mikrofons entfernen
setup-remove-cable = Auch VB-CABLE entfernen
setup-remove-rights = Windows fragt nach, bevor ein Treiber entfernt wird.
setup-drivers-stay = Die Treiber, die HushMic installiert hat, bleiben auf diesem PC: hushmic.exe fehlt oder ist gesperrt, und nur damit lassen sie sich entfernen. Installieren Sie dafür zuerst HushMic noch einmal.
setup-usb-stays = Der Treiber des HushMic-Mikrofons wurde nicht entfernt. Noch einmal versuchen? Mit „Nein“ bleibt er auf diesem PC.
setup-cable-stays = VB-CABLE wurde nicht entfernt. Noch einmal versuchen? Mit „Nein“ bleibt es auf diesem PC.

## The last 10 seconds

miccheck-quieter-much = Viel leiser
miccheck-quieter-clearly = Deutlich leiser
miccheck-quieter-slightly = Etwas leiser
miccheck-quieter-same = Etwa gleich
miccheck-db = ({ $db } dB)
miccheck-level-waiting = Sagen Sie ein paar Worte
miccheck-level-good = Klingt gut
miccheck-level-quiet = Sehr leise
miccheck-level-loud = Zu laut
miccheck-level-silent = Kein Ton

## Windows: the desktop notifications

notify-some-app-win = Eine andere App
notify-settings-unread-title-win = HushMic konnte Ihre Einstellungen nicht lesen
notify-settings-unread-body-win = Alle Einstellungen stehen wieder auf den Standardwerten, auch Ihre Tastenkürzel. Die alten liegen in der Datei config.toml.bad.
notify-unheard-title-win = Ihre Apps hören HushMic nicht
notify-cable-missing-body-win = VB-CABLE ist nicht installiert. Öffnen Sie HushMic, um es einzurichten.
notify-cable-old-body-win = VB-CABLE { $version } ist zu alt. Öffnen Sie HushMic, um die neue Version zu bekommen.
notify-cable-off-body-win = VB-CABLE ist in Windows deaktiviert. Öffnen Sie HushMic, um es zu aktivieren.
notify-cable-stuck-body-win = Windows kann VB-CABLE nicht starten. Öffnen Sie HushMic, dort steht, was hilft.
notify-cable-taken-body-win = { $app } nutzt VB-CABLE exklusiv. HushMic macht weiter, sobald es wieder frei ist.
notify-restart-body-win = Starten Sie Windows neu, um den Vorgang abzuschließen.
notify-usb-missing-body-win = Das HushMic-Mikrofon ist nicht installiert. Öffnen Sie HushMic, um es zu installieren.
notify-usb-unfit-body-win = HushMic kann den Treiber seines Mikrofons nicht nutzen. Öffnen Sie HushMic, dort steht, was hilft.
notify-usb-mic-off-body-win = Das HushMic-Mikrofon ist in Windows deaktiviert. Öffnen Sie HushMic, dort steht, was hilft.
notify-output-failed-body-win = HushMic versucht es weiter. Bleibt es dabei, öffnen Sie HushMic und kopieren Sie die Diagnose.
notify-mic-none-title-win = HushMic findet kein Mikrofon
notify-mic-none-body-win = Schließen Sie eines an. HushMic macht dann von selbst weiter.
notify-mic-denied-title-win = Windows lässt HushMic das Mikrofon nicht nutzen
notify-mic-denied-body-win = Öffnen Sie HushMic, von dort kommen Sie zum Schalter in den Einstellungen von Windows.
notify-mic-taken-title-win = { $app } nutzt Ihr Mikrofon exklusiv
notify-mic-taken-body-win = Schließen Sie die App oder wählen Sie ein anderes Mikrofon. HushMic macht dann von selbst weiter.
notify-mic-failed-title-win = HushMic kann Ihr Mikrofon nicht nutzen
notify-mic-failed-body-win = Ziehen Sie es ab und schließen Sie es wieder an, oder wählen Sie in HushMic ein anderes Mikrofon.
notify-sound-gone-title-win = HushMic erreicht den Audiodienst von Windows nicht
notify-sound-gone-body-win = Es macht von selbst weiter, sobald der Dienst wieder läuft. Dauert das lange, starten Sie Windows neu.
notify-processor-title-win = HushMic läuft auf diesem Prozessor nicht
notify-processor-body-win = Das Modell von HushMic braucht die Befehlssätze AVX2 und FMA.
notify-engine-failed-title-win = Die HushMic-Engine startet nicht
notify-engine-failed-body-win = Solange sie nicht läuft, hören Ihre Apps nichts von Ihnen. Vielleicht hilft es, HushMic neu zu installieren.
notify-crashing-title-win = Der Ton von HushMic bricht immer wieder ab
notify-crashing-body-win = HushMic hat ihn jedes Mal neu gestartet. Bleibt es dabei, öffnen Sie HushMic und kopieren Sie die Diagnose.
notify-running-again-body-win = Ihre Stimme kommt wieder bei Ihren Apps an.
notify-running-again-muted-body-win = Sie sind weiterhin stumm.
notify-off-body-win = { $count ->
    [one] { $apps } hört nichts von Ihnen, bis HushMic wieder eingeschaltet ist.
   *[other] { $apps } hören nichts von Ihnen, bis HushMic wieder eingeschaltet ist.
}
notify-quit-body-win = { $count ->
    [one] { $apps } hört nichts von Ihnen, bis HushMic wieder läuft.
   *[other] { $apps } hören nichts von Ihnen, bis HushMic wieder läuft.
}
notify-unplugged-body-win = { $count ->
    [one] Das HushMic-Mikrofon ist nicht mehr da. { $apps } hört jetzt nichts oder ein anderes Mikrofon, mit allen Geräuschen.
   *[other] Das HushMic-Mikrofon ist nicht mehr da. { $apps } hören jetzt nichts oder ein anderes Mikrofon, mit allen Geräuschen.
}
notify-moved-title-win = Wählen Sie in Ihren Apps „{ $device }“
notify-moved-body-win = { $count ->
    [one] { $apps } hört bis dahin nichts von Ihnen.
   *[other] { $apps } hören bis dahin nichts von Ihnen.
}
notify-moved-usb-body-win = { $count ->
    [one] { $apps } hört bis dahin nichts oder ein anderes Mikrofon, mit allen Geräuschen.
   *[other] { $apps } hören bis dahin nichts oder ein anderes Mikrofon, mit allen Geräuschen.
}
