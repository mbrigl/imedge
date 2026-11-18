# IMEdge in Rust: Agent-Prompts für die Migration

Stand 18.11.2026 · Grundlage: `imedge-zielarchitektur.md` (Abschnitt 12, Migrationsplan) und
`imedge-node-rust.md`

## Verwendung

1. Beide Dokumente in das neue Rust-Repository legen: `docs/zielarchitektur.md` und
   `docs/analyse.md`. Die Prompts verweisen auf diese Pfade.
2. Jeder Agent-Lauf bekommt **den gemeinsamen Kontext** (unten) und **genau einen Schritt-Prompt**.
3. Ein Prompt = ein Branch = ein Pull Request. Ein Mensch prüft und merged, bevor der nächste Prompt
   startet.
4. Platzhalter in `{{…}}` vor dem Start ersetzen.
5. Schritte mit 👤 sind menschliche Entscheidungen oder Betriebsaufgaben; der Agent bereitet nur vor.

| Prompt | Schritt | Art |
| --- | --- | --- |
| P0 | Entscheidungsvorlagen | 👤 Vorbereitung |
| P1a, P1b, P1c | Basislinie, Verträge, Protokollspezifikation | Agent |
| P2 | Workspace und Kern | Agent |
| P3 | Mesh und PKI | Agent |
| P4 | Compat-RPC und CLI | Agent |
| P5 | Pilot TCP und ICMP | Agent |
| P6a–P6d | SNMP-Kern | Agent |
| P7 | Metric-Store | Agent |
| P8a–P8d | Hub | Agent |
| P9 | Werkzeuge für den Schattenbetrieb | Agent + 👤 Betrieb |
| P10 | Rollout-Werkzeuge und Runbook | Agent + 👤 Betrieb |
| P11a, P11b | REST-Umstellung, erste Erweiterungen | Agent |

---

## Gemeinsamer Kontext (jedem Prompt voranstellen)

```text
Du arbeitest an einer Neuimplementierung des IMEdge-Nodes in Rust.

HINTERGRUND
IMEdge ist ein verteiltes Monitoring-System aus dem Icinga-Umfeld. Die heutige
Implementierung ist PHP (Repos unter https://github.com/im-edge). Ziel ist es,
extrem viele Metriken in kurzer Zeit zu erfassen, dazu Inventar, Status,
Ereignisse und Discovery. Die Rust-Version muss mit PHP-Nodes und dem
Icinga-Web-2-Modul im Mischbetrieb funktionieren.

VERBINDLICHE DOKUMENTE (vor Beginn lesen)
- docs/zielarchitektur.md – Zielarchitektur, Ports, Adapter, Crate-Auswahl,
  Bruchanalyse, Migrationsplan, Referenzstand der PHP-Repos (mit Commits)
- docs/analyse.md – Analyse der PHP-Implementierung
Bei Widersprüchen gilt docs/zielarchitektur.md. Wenn du einen Widerspruch
oder eine Lücke findest, notiere ihn im PR statt ihn still aufzulösen.

ARCHITEKTURREGELN
1. Hexagonal: Domäne (synchron, ohne I/O) → Anwendung (Anwendungsfälle,
   Port-Traits) → Adapter → Composition Root (crate imedge-node).
   Domäne und Anwendung hängen nicht von tokio, sqlx, async-snmp oder
   anderen Infrastruktur-Crates ab.
2. Nutzung von außen nur über den Management-Port. Icinga-spezifisches
   Wissen lebt ausschließlich im Compat-RPC-Adapter.
3. Messwerte bleiben auf dem Node, der sie erfasst. Kein persistenter
   Zwischenspeicher im Messwert-Pfad. redb nur für Inventar und Konfiguration.
4. Rollen edge, hub, all-in-one sind Verdrahtungen im Composition Root,
   keine eigenen Codebasen.

ABHÄNGIGKEITSREGELN
- Reines Rust bevorzugen, wo es produktionsreif ist.
- Keine Systembibliotheken (kein OpenSSL, native-tls, libsqlite3, net-snmp,
  librrd). Mitkompilierter C-Code nur, wo ausdrücklich erlaubt: derzeit
  ausschließlich ring als TLS-Krypto-Provider.
- Gesperrt: openssl, openssl-sys, native-tls, aws-lc-rs, aws-lc-sys,
  zstd-sys, libsqlite3-sys, snmptools, rrd.
- Vor jedem neuen Crate: prüfen, ob es C übersetzt (build.rs, cc) oder
  Systembibliotheken linkt. Wenn ja: nicht verwenden, im PR begründen.
- Crates und Versionen laut docs/zielarchitektur.md, Abschnitt 9 und 10.
  Abweichungen nur mit Begründung im PR.

KOMPATIBILITÄT
- Wire-Protokoll zu PHP-Nodes, Compat-RPC-Methoden, MySQL-Schema und
  RRD-Dateien bleiben unverändert, solange kein Prompt etwas anderes sagt.
- Socket-Pfad /run/imedge/node.sock und Dienstname imedge bleiben.

ARBEITSWEISE
- Kleine, nachvollziehbare Commits. Tests zu jeder Funktion.
- Vor dem Abschluss: cargo fmt, cargo clippy -D warnings, cargo test,
  cargo deny check, CI-Gates aus P2 lokal ausführen.
- Keine Funktionalität erfinden, die in den Dokumenten nicht steht.
- Wenn ein Abnahmekriterium nicht erreichbar ist: stoppen, Ursache und
  Optionen im PR beschreiben, nicht das Kriterium aufweichen.

ABSCHLUSS JEDES LAUFS
Liefere im PR-Text:
1. Was umgesetzt wurde (Stichpunkte)
2. Ergebnis jedes Abnahmekriteriums mit dem Befehl, der es prüft
3. Abweichungen von den Dokumenten und offene Fragen
4. Vorschlag für Änderungen an docs/zielarchitektur.md, falls nötig
```

---

## P0 👤 Entscheidungsvorlagen

```text
AUFGABE
Bereite für die offenen Entscheidungen K2–K10 und K12 aus
docs/zielarchitektur.md (Abschnitt "Fehlende Anforderungen und
Klärungsbedarf") je eine Entscheidungsvorlage vor. Du triffst keine
Entscheidung.

JE VORLAGE
- Frage in einem Satz
- Optionen (2–4), je mit Auswirkung auf Architektur, Aufwand und Risiko
- Was im Code oder in den Dokumenten davon abhängt (konkrete Abschnitte)
- Welche Information fehlt, um zu entscheiden
- Empfehlung mit Begründung, klar als Empfehlung markiert

BESONDERS
- K7 (Lizenz): Liste für jedes PHP-Repo aus dem Referenzstand die
  Lizenzlage (LICENSE-Datei, composer.json) und welche Artefakte die
  Rust-Version übernehmen würde (scenarios.json, DB-Schema,
  Protokolldetails). Keine Rechtsberatung; formuliere Fragen an die
  Rechtsabteilung bzw. den Upstream.
- K3 (Mengengerüst): Formular mit den Größen, die für Benchmarks und
  Auslegung nötig sind.

AUSGABE
docs/entscheidungen.md, eine Vorlage pro Abschnitt.

ABNAHME
Jede Vorlage nennt Optionen, Abhängigkeiten und fehlende Informationen.
```

---

## P1a Testumgebung und PHP-Basislinie

```text
AUFGABE
Baue eine reproduzierbare Testumgebung und miss die Leistung der heutigen
PHP-Implementierung als Basislinie.

EINGABEN
- PHP-Node und Features in den Versionen aus docs/zielarchitektur.md,
  Abschnitt "Referenzstand"
- Aufgezeichnete SNMP-Walks: {{PFAD_ZU_WALKS}} (falls leer: Walks mit
  snmpsim-Beispieldaten für jedes Szenario aus scenarios.json erzeugen
  und das im Bericht kennzeichnen)
- Mengengerüst: {{MENGENGERUEST oder "aus docs/entscheidungen.md K3"}}

UMSETZUNG
- Docker-Compose (oder gleichwertig) mit: snmpsim, MySQL/MariaDB in der
  Version aus K5, PHP-Node mit snmp-, metrics-, inventory-feature.
- Lastgenerator, der die Target-Zahl schrittweise bis zur Sättigung erhöht.
- Messung aller Kennzahlen aus docs/zielarchitektur.md, Abschnitt 8,
  "Abnahmekriterien": Messwerte/s je Node bis rrdcached BATCH,
  Targets/s, p50/p99 je Szenario, End-to-End-Latenz bis MySQL,
  Discovery-Adressen/s, CPU und RAM je 1.000 Targets, Änderungen/s in MySQL.
- Für jede Kennzahl festhalten, was bei Sättigung begrenzt (CPU, Platte,
  Netz, Gerät).

AUSGABE
- bench/ mit Aufbau, Skripten und README
- docs/basislinie.md mit Messwerten, Hardware, Versionen, Sättigungsursache

ABNAHME
- Ein Befehl startet die Umgebung und führt alle Messungen aus.
- Zwei Läufe weichen je Kennzahl um höchstens 10 % ab.
```

## P1b Compat-Verträge aufzeichnen

```text
AUFGABE
Halte das heutige RPC-Verhalten des PHP-Nodes so fest, dass es als
automatischer Vertragstest gegen jeden Node laufen kann.

UMSETZUNG
- Vervollständige die Liste der vom Web-Modul genutzten Methoden.
  Ausgangspunkt: 31 Methoden aus docs/zielarchitektur.md, Abschnitt 11.
  Durchsuche icingaweb2-module-imedge und web-* auch nach dynamisch
  zusammengesetzten Methodennamen.
- Zeichne für jede Methode Anfrage und Antwort am Unix-Socket eines
  laufenden PHP-Nodes (aus P1a) auf, inkl. Fehlerfällen.
- Besonders: Positionsformate (+, -, 0-0, <ms>-<n>) bei streamDbChanges,
  getDbStream, streamDiscoveryJobResults.
- Erzeuge daraus eine Vertragstest-Suite (Rust, eigenes Crate
  imedge-contract-tests), die gegen einen beliebigen Socket läuft.
  Felder, die sich naturgemäß ändern (Zeitstempel, UUIDs), werden
  strukturell statt wörtlich verglichen.

AUSGABE
- crates/imedge-contract-tests
- docs/compat-vertrag.md: Methodenliste mit Parametern, Antwortform, Fehlern

ABNAHME
- Suite läuft gegen den PHP-Node vollständig grün.
- Jede Methode hat mindestens einen Erfolgs- und einen Fehlerfall.
```

## P1c Protokollspezifikation und Schema einfrieren

```text
AUFGABE
Spezifiziere das Protokoll zwischen Nodes und friere das DB-Schema ein.

UMSETZUNG
- Aus node, jsonrpc, protocol-netstring, distance-router und den
  Feature-Repos (Commits laut Referenzstand) ableiten und dokumentieren:
  Netstring-Framing, JSON-RPC-Varianten (Request, Notification,
  Response, Fehlercodes), Routing-Nachrichten, Ablauf von
  Verbindungsaufbau und TLS, Peer-Typen, Änderungsstrom-Einträge
  (table, action, key, checksum, keyProperties, value).
- DB-Schema: mysql.sql und alle Migrationen bis upgrade_14
  (Mandanten) als Referenz übernehmen. Liste die Szenario-Zieltabellen,
  die im Schema fehlen (z. B. device_software_installed, bgp_peer),
  mit Einschätzung, ob die Szenarien aktiv sind.
- Lege aufgezeichnete Beispiel-Nachrichten als Testdaten ab.

AUSGABE
- docs/wire-protokoll.md
- schema/mysql-referenz/ (Kopie mit Herkunft und Commit)
- docs/schema-luecken.md

ABNAHME
Ein Entwickler ohne PHP-Kenntnis kann anhand der Spezifikation einen
Client schreiben, der mit einem PHP-Node RPCs austauscht (wird in P3
geprüft).
```

---

## P2 Workspace und Kern

```text
AUFGABE
Lege das Gerüst der hexagonalen Architektur an, mit allen Qualitätsregeln
als CI-Gates.

UMSETZUNG
- Cargo-Workspace mit den Crates aus docs/zielarchitektur.md
  (imedge-node, imedge-core bzw. -domain/-app, imedge-rpc, imedge-pki,
  imedge-store, imedge-snmp, feature-*). Port-Traits laut Abschnitt 4
  als leere bzw. minimale Definitionen.
- Profile edge, hub, all-in-one als Cargo-Features und im
  Composition Root.
- TLS-Provider an genau einer Stelle festlegen (ring).
- Konfiguration: eine TOML-Datei mit Schema-Validierung; Import-Werkzeug
  `imedge config import`, das die JSON-Konfiguration eines PHP-Nodes
  (Node-Einstellungen, Feature-JSON, aktivierte Features) übersetzt.
- Logging mit tracing (journald-Ausgabe), sd-notify, sauberer Shutdown.
- RPM-Paket und systemd-Unit (Dienst imedge, Socket /run/imedge/node.sock,
  AmbientCapabilities nur so weit nötig).
- CI:
  * cargo fmt, clippy -D warnings, test
  * cargo deny mit Sperrliste aus dem gemeinsamen Kontext
  * `cargo tree -i cc` darf nur ring enthalten
  * statische Builds für x86_64- und aarch64-unknown-linux-musl,
    Prüfung mit ldd, dass nichts dynamisch gelinkt ist
  * Abhängigkeitsprüfung: Domänen- und Anwendungs-Crates ohne tokio,
    sqlx, async-snmp, redb, rustls

ABNAHME
- Paket installiert, Dienst startet, meldet sich bei systemd bereit,
  beendet sich sauber.
- Import-Werkzeug übersetzt die Konfiguration des PHP-Nodes aus P1a
  ohne Verlust (Test vergleicht Feld für Feld).
- Alle CI-Gates grün; ein absichtlich eingefügtes openssl-Crate lässt
  die CI fehlschlagen (Test im PR zeigen, danach entfernen).
```

---

## P3 Mesh und PKI

```text
AUFGABE
Mach den Rust-Node zu einem vollwertigen Mitglied eines bestehenden
PHP-Netzes.

UMSETZUNG
- PeerLink-Adapter: Netstring-Codec (tokio-util), JSON-RPC nach
  docs/wire-protokoll.md, rustls mit ring, ausgehende und eingehende
  Verbindungen, Wiederverbindung.
- Distance-Vector-Routing kompatibel zu distance-router.
- Strikte mTLS-Prüfung nach docs/zielarchitektur.md, Abschnitt 5
  ("mTLS und Berechtigungen" in docs/analyse.md):
  * Client-Zertifikat immer Pflicht, kein Sonderpfad für selbstsignierte
  * Node-UUID im Zertifikat (URI-SAN), Prüfung gegen erwartete UUID
  * Rollen als X.509-Erweiterung (peer, control, admin); jeder
    RPC-Namespace deklariert die nötige Rolle, der Dispatcher prüft
  * Übergangsmodus: PHP-Zertifikate ohne UUID/Rolle nur als peer,
    mit Warnung im Log; per Konfiguration abschaltbar
- PKI: neue Schlüssel ECDSA P-256 mit x509-cert und p256 (reines Rust);
  Signieren mit der bestehenden RSA-CA über ring (nicht das rsa-Crate);
  Enrollment-Token für neue Nodes; CLI-Befehle csr, sign, trust,
  certificate kompatibel zur PHP-CLI.

ABNAHME (automatisierter Integrationstest mit PHP-Nodes aus P1a)
- Rust-Node verbindet sich ausgehend und eingehend mit PHP-Nodes.
- RPC-Aufrufe in beide Richtungen, Routen über mindestens zwei Hops.
- Ein Zertifikat ohne Rolle erhält keinen Zugriff auf Admin-Methoden.
- Ein Zertifikat einer fremden CA wird abgewiesen.
- Ein Zertifikat mit falscher UUID wird abgewiesen.
```

---

## P4 Compat-RPC und CLI

```text
AUFGABE
Icinga Web 2 soll den Rust-Node bedienen können, ohne dass sich am
Web-Modul etwas ändert.

UMSETZUNG
- Management-Port: Anwendungsfälle für den Bereich Node
  (Identität, Einstellungen, Features, Verbindungen, Listener, Routen,
  Neustart).
- Compat-RPC-Adapter am Unix-Socket /run/imedge/node.sock, der die
  node.*-Methoden aus docs/compat-vertrag.md auf den Management-Port
  abbildet; Weiterleitung an entfernte Nodes über PeerLink.
- node.enableFeature wird NICHT angeboten (bewusster Bruch, siehe
  Bruchanalyse); Antwort: definierter Fehler.
- node.wait nur in Debug-Builds.
- CLI (clap) über denselben Socket.
- Lokaler Zugriff über Dateirechte des Sockets; Admin-Rolle gilt für
  lokale Verbindungen.

ABNAHME
- Vertragstests aus P1b für node.* gegen den Rust-Node grün.
- Manuelle Prüfung: Node-Ansichten im Web-Modul (Name, Verbindungen,
  Listener, Features, Routen) zeigen den Rust-Node korrekt.
  Screenshots im PR.
```

---

## P5 Pilot TCP und ICMP

```text
AUFGABE
Beweise das protokollneutrale Szenario-Modell und den PollCollector an
zwei einfachen Techniken.

UMSETZUNG
- Domäne: Szenario aus Quelle, Abbildung, Ziel (docs/zielarchitektur.md,
  Abschnitt 10); Scheduler mit Slot-Verteilung als Grundgerüst;
  RawSample → Measurement / Event.
- PollCollector-Trait in der Anwendungsschicht.
- Adapter TCP (tokio TcpStream) mit gleicher Semantik wie tcp-feature
  (Port offen, Antwortzeit).
- Adapter ICMP mit surge-ping; unprivilegiert über DGRAM-Sockets,
  Fallback mit CAP_NET_RAW; ein Socket für viele Ziele.
- Messwerte zunächst in einen In-Memory-MetricSink (RRD folgt in P7).

ABNAHME
- TCP-Ergebnisse für eine Zielliste identisch zum PHP-tcp-feature
  (Vergleichstest).
- ICMP: Latenz und Verlust plausibel gegen das System-ping
  (Abweichung < 1 ms Median im lokalen Netz).
- 10.000 ICMP-Ziele mit einem Socket ohne Fehler (Lasttest).
```

---

## P6a SNMP-Adapter

```text
AUFGABE
Implementiere den SnmpPort mit allen heutigen SNMP-Varianten.

UMSETZUNG
- Adapter über async-snmp (Version pinnen, Feature crypto-rustcrypto,
  ohne mib, ohne crypto-fips), vollständig hinter dem SnmpPort-Trait.
- Operationen: get, getNext, getBulk, walk, probe (für Discovery).
- Versionen v1, v2c, v3. Auth: MD5, SHA-1, SHA-224, SHA-256, SHA-384,
  SHA-512. Privacy: DES, 3DES, AES-128, AES-192, AES-256, AES-192C,
  AES-256C (Cisco-Schlüsselerweiterung). Falls async-snmp die
  C-Varianten nicht unterstützt: Schlüsselerweiterung im Adapter
  ergänzen und gegen Testvektoren prüfen.
- Mehrere UDP-Sockets (einer je Kern), Engine-Cache, Master-Key-Cache.
- Zugangsdaten nie loggen; im Speicher mit zeroize.

ABNAHME
- Für jede Kombination aus Version, Auth und Privacy ein Test gegen
  snmpsim (bzw. Testvektoren für AES-C).
- Lasttest: Anfragen/s mindestens auf PHP-Basislinie aus
  docs/basislinie.md bei gleicher CPU.
```

## P6b Szenario-Modell und Import

```text
AUFGABE
Übertrage alle SNMP-Szenarien in das protokollneutrale Modell.

UMSETZUNG
- Importer: scenarios.json (Commit laut Referenzstand) → neues Format.
- Die fünf Szenarien, die nur als PHP-Klasse existieren (BGP4v2,
  Cisco-VRF, Cisco-Sensoren, CPU älterer Cisco-Geräte, ipAddrTable),
  aus dem PHP-Code ableiten und ergänzen.
- DataMangler, Lookup-Maps und Typumwandlungen in der Domäne
  nachbilden; Verhalten 1:1 wie PHP.
- Zielabbildung auf dieselben Tabellen und Spalten (dbTable, dbColumn)
  und Metriken wie heute.
- Szenario-Definitionen als Daten im Repo, beim Build validiert.

ABNAHME
- Für jeden aufgezeichneten Walk aus P1a erzeugt die Domäne exakt die
  Inventarzeilen und Messwerte, die der PHP-Node erzeugt
  (Golden-File-Tests, eine Datei je Szenario und Gerät).
- Keine Szenario-Logik im SNMP-Adapter.
```

## P6c Scheduler, Zustandsspeicher und Änderungsstrom

```text
AUFGABE
Portiere den Scheduler und ersetze redis-tables durch redb.

UMSETZUNG
- Slot-Scheduler und Target-Health 1:1 nach dem PHP-Verhalten
  (SlotTracker, SnmpTargetSlots); Ereignisse Interface up/down, Boot.
- StateStore-Adapter auf redb: Tabellen mit Checksummen, Diff,
  Changelog mit monotoner Sequenz in derselben Transaktion; Schreib-
  vorgänge gebündelt (ein Schreiber).
- Management-Port "Änderungsstrom": changes_since, changes_before.
- Compat-Ausgabe der Positionen als <ms>-<n>, +, -, 0-0 laut
  docs/compat-vertrag.md.
- Startposition so wählen, dass sie größer ist als jede vom PHP-Hub
  gespeicherte Position für diesen Node (Konfigurationswert beim Import).

ABNAHME
- Scheduler verteilt Last wie PHP (Vergleich der Slot-Belegung).
- Gleiche Eingaben → gleiche Änderungseinträge wie redis-tables
  (table, action, key, checksum, keyProperties, value).
- Vertragstests streamDbChanges und getDbStream grün.
- Absturz während eines Schreibvorgangs verliert keine bestätigte
  Änderung (Test mit abgebrochenem Prozess).
```

## P6d Discovery und Compat snmp.*

```text
AUFGABE
Discovery und alle snmp.*-Methoden des Compat-Vertrags.

UMSETZUNG
- Domäne Discovery-Job (Zustände, Ergebnisse); IP-Generatoren wie
  ip-list-generator; Ratenbegrenzung, Standard wie PHP.
- Anwendungsfälle scanRanges, getDiscoveryJobs, getDiscoveryJobResults,
  streamDiscoveryJobResults, stopDiscoveryJob, deleteDiscoveryJobResults.
- Übrige snmp.*-Methoden: scenario, triggerScenario, scenarioObject,
  getScenarioDefinitions, getSchedulerSlotTargets, getKnownTargetsHealth,
  setCredentials, setKnownTargets, get, getNextNew, getBulkNew,
  getFromTarget, walk.

ABNAHME
- Vertragstests für alle snmp.*-Methoden grün.
- Discovery eines /16 gegen snmpsim findet dieselben Geräte wie PHP;
  Adressen/s mindestens auf Basislinie bei gleicher Rate.
- Web-Modul: Discovery-Ansichten funktionieren (Screenshots).
```

---

## P7 Metric-Store

```text
AUFGABE
Messwerte lokal in RRD speichern, mit kürzerem Pfad als PHP.

UMSETZUNG
- Eigener rrdcached-Client (Textprotokoll, Unix-Socket), BATCH,
  Fehlerbehandlung für veraltete Updates wie MainUpdateHandler.
- MetricSink: begrenzter Kanal im Speicher → Bündelung → BATCH.
  Kein JSON, kein Redis, keine Persistenz im Pfad.
- Store-Verwaltung und RRD-Dateiinventar (Metadaten in redb, Sync des
  rrd_file-Inventars über den Änderungsstrom wie heute).
- MetricQuery: graph über rrdtool als externen Prozess; data, first,
  last, pending, calculate, info, tune, merge, flush, forget, delete.
- Compat: rrd.*, metrics.*, metricStore.*.
- Rrdtool-Locale und Binärpfade konfigurierbar (keine festen Werte).
- Selbstüberwachung des Nodes als Messwerte.

ABNAHME
- Gleiche Messwertfolge → RRD-Dateien mit gleichen Werten wie PHP
  (rrdtool fetch-Vergleich).
- Vertragstests für rrd.*, metrics.*, metricStore.* grün.
- Messwerte/s je Node mindestens auf PHP-Basislinie; Bericht, ob
  CPU oder Platte begrenzt.
- web-grapher zeigt Graphen eines Rust-Nodes (Screenshots).
```

---

## P8a Inventory-Repository

```text
AUFGABE
Änderungsströme aller Nodes in die zentrale MySQL-Datenbank schreiben.

UMSETZUNG
- Adapter mit sqlx (mysql, tls-rustls-ring-webpki), Schema aus
  schema/mysql-referenz inkl. Mandanten; Migrationen weiterführen.
- Ströme lokal und über PeerLink lesen; Position und Fehlerstatus je
  Node in datanode wie heute.
- Gebündelte Mehrzeilen-Upserts je Tabelle in einer Transaktion,
  Reihenfolge je Schlüssel erhalten. Semantik bei doppelten Schlüsseln
  als Upsert festlegen und dokumentieren.
- Node-Registrierung, Single-Instance-Sperre, Aufräumen verwaister
  Instanzen wie DbHandler.
- Fehlende Szenario-Tabellen laut docs/schema-luecken.md: Verhalten
  nach Entscheidung (Tabelle anlegen oder Szenario-Ziel überspringen
  und melden), aber nie den Abgleich eines Nodes anhalten.

ABNAHME
- Nach gleicher Eingabe identische Tabelleninhalte wie beim PHP-Hub
  (Vergleich per Abfrage über alle Tabellen).
- Änderungen/s in MySQL mindestens auf Basislinie.
- Abbruch und Neustart setzen an der gespeicherten Position fort.
```

## P8b Konfigurationsverteilung und Schutz der Zugangsdaten

```text
AUFGABE
Credentials und Targets je Node verteilen und Zugangsdaten schützen (A9).

UMSETZUNG
- ConfigSource-Adapter: Abfragen wie SnmpFeatureLoader (snmp_agent,
  snmp_discovery_candidate, system_lifecycle), mit Mandanten.
- Verteilung bei Verbindungsaufbau und bei Änderung, nur an den
  zuständigen Node.
- Zugangsdaten verschlüsselt (aes-gcm oder chacha20poly1305, RustCrypto)
  in der Übertragung zusätzlich zu mTLS und im Ruhezustand im redb des
  Edge-Nodes. Schlüsselverwaltung nach Entscheidung in
  docs/entscheidungen.md; falls offen: Vorschlag im PR.
- Klartext-Spalten in MySQL bleiben bis zur Entscheidung unverändert;
  Migrationspfad zu verschlüsselten Spalten dokumentieren.

ABNAHME
- Ein Edge-Node erhält genau seine Targets und Credentials, nicht die
  anderer Nodes oder Mandanten (Test mit zwei Nodes, zwei Mandanten).
- Zugangsdaten erscheinen weder im Log noch unverschlüsselt im redb.
```

## P8c Icinga-Ingest und Export

```text
AUFGABE
Icinga-Daten auf dem Hub übernehmen.

UMSETZUNG
- PushReceiver bzw. PollCollector für Perfdata-Spool und
  Icinga-API-Event-Stream (reqwest ohne Standard-Features, ring).
- Ziel: eigener Metric-Store auf dem Hub, gleiche RRD-Struktur wie
  metrics-feature heute.
- Optionaler Export (InfluxDB oder Prometheus Remote-Write) als Adapter;
  nur einen Exportweg umsetzen, nach Entscheidung.

ABNAHME
- Gleiche Perfdata → gleiche RRD-Werte wie PHP.
- Ausfall der Icinga-API führt zu Wiederverbindung ohne Datenverlust
  der Spool-Verarbeitung.
```

## P8d REST-API v1

```text
AUFGABE
Eine abstrakte, versionierte REST-API, unabhängig von Icinga Web 2.

UMSETZUNG
- axum + utoipa; Pfade /api/v1/... für Nodes, Inventar (neu:
  Abfragen von Geräten, Interfaces, Entities, Sensoren usw.),
  Metriken (Daten, Graph), Discovery, Konfiguration.
- Ausschließlich über den Management-Port; keine SQL-Tabellennamen,
  keine Redis-Positionen, keine Icinga-Begriffe in der API.
- Authentifizierung nach K10; Mandanten in jeder Abfrage.
- OpenAPI-Dokument im Build erzeugt und veröffentlicht.
- Die heutigen JSON-Endpunkte des Web-Moduls (Grafana-Geräte,
  -Interfaces, -Metriken) fachlich abdecken.

ABNAHME
- OpenAPI-Dokument vollständig, Beispielanfragen als Tests.
- Ein Mandant sieht keine Daten eines anderen (Test).
- Grafana kann Geräte, Interfaces und Metriken über REST lesen
  (Beispiel-Dashboard im PR).
```

---

## P9 Werkzeuge für den Schattenbetrieb (Agent) 👤 Betrieb

```text
AUFGABE
Baue die Werkzeuge, mit denen ein Pilotstandort PHP- und Rust-Node
parallel betreibt und täglich vergleicht. Den Betrieb selbst führen
Menschen durch.

UMSETZUNG
- Vergleichswerkzeug `imedge-compare`:
  * Inventar: zwei MySQL-Datenbanken tabellenweise vergleichen,
    Abweichungen nach Gerät, Tabelle, Spalte gruppieren
  * Messwerte: RRD-Dateien beider Nodes über einen Zeitraum
    vergleichen, Toleranz konfigurierbar
  * Bericht als Markdown und JSON
- Leistungsmessung im Betrieb: CPU, RAM, Messwerte/s, Änderungen/s
  beider Nodes über die Laufzeit.
- Runbook docs/schattenbetrieb.md: Aufbau, getrennte DBs und Stores,
  tägliche Prüfung, Abbruchkriterien.

ABNAHME
- Werkzeug findet absichtlich eingebaute Abweichungen in Testdaten.
- Runbook ist ohne Rückfragen ausführbar (Probelauf in der
  Testumgebung aus P1a).
```

## P10 Rollout-Werkzeuge und Runbook (Agent) 👤 Betrieb

```text
AUFGABE
Bereite die Umstellung aller Nodes vor. Die Umstellung selbst führen
Menschen durch.

UMSETZUNG
- `imedge migrate`: liest Konfiguration, Zertifikate und Positionen eines
  PHP-Nodes, setzt die Startposition des Änderungsstroms oberhalb der
  zuletzt gespeicherten oder stößt einen Vollabgleich über Checksummen
  an; RRD-Dateien werden weiterverwendet.
- Zertifikate neu ausstellen mit Node-UUID und Rollen; Übersicht, welche
  Nodes noch Zertifikate ohne Rolle haben; danach Übergangsmodus aus.
- CA-Umstellung auf ECDSA: neue CA, alte RSA-CA bleibt im Trust-Store
  bis alle Zertifikate erneuert sind.
- Rückweg: PHP-Paket bleibt installierbar, Redis-Daten werden bis zur
  Abnahme aufbewahrt; Rückweg-Skript.
- Runbook docs/rollout.md mit Reihenfolge, Prüfpunkten, Rückweg.

ABNAHME
- Probelauf in der Testumgebung: PHP-Netz mit drei Nodes vollständig
  auf Rust umgestellt, kein Datenverlust (Vergleich vorher/nachher),
  Rückweg einmal erfolgreich durchgespielt.
```

---

## P11a Web-Modul auf REST umstellen

```text
AUFGABE
Schrittweise Umstellung des Icinga-Web-2-Moduls von direktem DB-Zugriff
und Compat-RPC auf die REST-API.

UMSETZUNG
- Liste aller DB-Zugriffe und RPC-Aufrufe des Web-Moduls mit der
  passenden REST-Ressource; fehlende Ressourcen in der API ergänzen.
- Umstellung Ansicht für Ansicht im Web-Modul (PHP), jeweils eigener PR.
- Erst wenn keine Ansicht mehr direkt auf die DB zugreift: Schema als
  privat markieren; Compat-RPC bleibt als optionaler Adapter.

ABNAHME
- Je umgestellter Ansicht: gleiche Darstellung wie vorher (Screenshots).
- Am Ende: keine SQL-Abfrage des Web-Moduls mehr auf IMEdge-Tabellen.
```

## P11b Erste Erweiterungen

```text
AUFGABE
Die erste Stufe neuer Erfassungstechniken nach docs/zielarchitektur.md,
Abschnitt 10: SNMP-Traps/Informs, Syslog, HTTP(S)/TLS-Ablauf/DNS.

UMSETZUNG
- PushReceiver für Traps (async-snmp notification) und Syslog
  (syslog_loose); EventSink-Port; begrenzte Puffer, bei Überlast
  verwerfen und zählen.
- PollCollector für HTTP(S), TLS-Zertifikatsablauf (x509-parser), DNS
  (hickory-resolver).
- Ports < 1024 über AmbientCapabilities, nicht als root.
- Szenarien im protokollneutralen Format; Ereignisse und Messwerte
  über die bestehenden Wege.

ABNAHME
- Je Technik: Integrationstest, Szenario-Beispiel, Doku.
- Lasttest Syslog und Traps: Eingangsrate bis zur Sättigung gemessen,
  keine Blockade des SNMP-Pfads.
```

Weitere Erweiterungen (gNMI, Redfish, Prometheus/OTLP, NETCONF, verdichtete Flows, OT-Protokolle)
nach demselben Muster als eigene Prompts, wenn K12 die Reihenfolge festlegt.
