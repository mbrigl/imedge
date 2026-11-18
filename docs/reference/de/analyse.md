# IMEdge Node in Rust: Funktionsmatrix und Verbesserungen

Stand 18.11.2026 · [Analysierte Commits](#9-referenzstand-der-analysierten-repos) · Grundlage: Code
von node, snmp-, metrics-, inventory-, tcp- und ssh-feature sowie redis-tables, jsonrpc,
distance-router, snmp und snmp-engine

**Inhalt:** [Kurzfazit](#1-kurzfazit) · [Architekturbewertung](#2-architekturbewertung-und-zielbild)
· [Funktionsmatrix](#3-funktionsmatrix) · [Standard-Crates](#4-standard-crates-statt-eigenbau) ·
[mTLS & Berechtigungen](#5-mtls-und-berechtigungen) · [Redis am Edge](#6-braucht-der-edge-redis) ·
Verbesserungen (Abschnitt 7) · [Architektur & Migration](#8-rust-architektur-und-migrationspfad) ·
[Referenzstand](#9-referenzstand-der-analysierten-repos)

> **Leitlinie:** Kein 1:1-Port. Wo der PHP-Code Umwege, Lücken oder Altlasten des Prozessmodells
> hat, wird es in Rust einfacher und besser gelöst. Kompatibel bleiben muss nur das Wire-Protokoll,
> solange PHP- und Rust-Nodes gemischt laufen.

---

## 1. Kurzfazit

Ein Rewrite in Rust inklusive der Features ist machbar. Der Node-Kern ist klein (rund 900 Zeilen PHP
in `src/*.php` plus RPC- und Worker-Klassen); das Gewicht liegt in den Features und Bibliotheken,
zusammen grob 24.000 Zeilen PHP.

| Aufwand | Bereiche |
| --- | --- |
| 🟢 einfach | Daemon, CLI, RPC-Transport, Routing, Control-Socket, TCP- und SSH-Feature |
| 🟡 mittel | PKI/CA, Feature-Plugin-Modell, lokaler Zustandsspeicher (Redis-Ersatz), SNMP-Protokoll über Standard-Crate, Metrics- und Inventory-Feature |
| 🔴 aufwendig | Die rund 30 SNMP-Polling-Szenarien mit ihrem gerätespezifischen Wissen. SNMP-Protokoll und MIB-Parsing übernehmen Standard-Crates |

**Grobe Schätzung für ein kleines Team**

| Paket | Personenmonate |
| --- | ---: |
| Kern: RPC, PKI, Routing, Control-Socket | 2–3 |
| SNMP-Stack inkl. Szenarien (mit async-snmp) | 3–5 |
| Metrics- und Inventory-Feature | 3–4 |

Das ist eine Größenordnung, keine Planung. Der wichtigste Gewinn: Ohne PHP-Prozessmodell entfallen
Worker-Prozesse und der Großteil des Redis-Bedarfs; heraus kommt ein einzelnes statisches Binary.

---

## 2. Architekturbewertung und Zielbild

Die Grundidee ist schlüssig, die Umsetzung gewachsen und unfertig (35 TODOs allein im Node-Kern,
Projekt vor der ersten Alpha). In Rust wird die Architektur nicht nachgebaut, sondern mit klaren
Rollen, Datenflüssen und Schnittstellen neu geschnitten.

### Was schlüssig ist und bleibt

- **Ein Binary, Rolle über Features:** derselbe Code für alle Nodes.
- **Mesh mit Distance-Vector-Routing:** Edge-Nodes verbinden sich ausgehend; gut für Standorte
  hinter NAT und Firewalls.
- **Änderungsstrom je Node mit Positionszeiger:** fortsetzbarer Sync nach Verbindungsabbrüchen.
- **mTLS und JSON-RPC** als einheitlicher Kommunikationsweg.

### Was nicht schlüssig ist

| Problem | Befund im Code | Folge |
| --- | --- | --- |
| Prozess-Wildwuchs | Node + Worker + Haupt-Redis; je Metric-Store eigenes Redis, rrdcached und rrdtool (`MetricStoreRunner`) | Viele bewegliche Teile am Edge |
| Edge- und Zentralaufgaben vermischt | inventory-feature hält DB-Zugangsdaten und verteilt SNMP-Credentials und Targets an Peers; metrics-feature liest den Icinga-Perfdata-Spool | Sensible Zugangsdaten auf Edge-Nodes |
| Unklares Vertrauensmodell | `isCa()` liefert fest `false`, `RpcConnections::ca()` legt bei Bedarf trotzdem eine CA an und signiert sich selbst (Code laut TODO aus `CaApi` dupliziert) | Jeder Node kann eigene CA werden |
| Keine Feature-Schnittstelle | `feature.php` per `include` mit Zugriff auf Interna; `Services` gibt Redis-Clients direkt heraus; `Events` mit „TODO: remove?“ | Redis ist faktisch die Feature-API |
| Hartkodierte Werte | Locale `de_DE.UTF8`, `/opt/rrdtool/bin/rrdcached`, NTP-Server `2.de.pool.ntp.org` | Schlecht portierbar |
| Code per RPC nachladen | `enableFeature(name, sourcePath)` verlinkt einen beliebigen lesbaren Pfad und inkludiert dessen `feature.php`; jede eingehende Verbindung darf das | Jeder Zertifikatsinhaber kann PHP-Dateien auf dem Node ausführen lassen |

### Zielbild in Rust

Die ausführliche hexagonale Zielarchitektur mit Ports, Adaptern, Performance-Kriterien und
Bruchanalyse steht in `imedge-zielarchitektur.md`.

| Rolle | Aufgaben | Hat nicht |
| --- | --- | --- |
| **Edge-Node** | SNMP-Polling und Discovery, TCP-Checks, **lokaler Metric-Store (rrdcached, wie heute)**, lokaler Puffer für Inventaränderungen (Store-and-Forward), Weiterleiten über das Mesh | DB-Zugangsdaten, fremde Credentials |
| **Hub-Node** | Inventory-DB, Konfiguration verteilen, Icinga-Anbindung (Perfdata in einen eigenen Metric-Store), CA oder Anbindung an externe CA | – |

- **Datenfluss nach unten:** Konfiguration vom Hub zum Edge; jeder Edge-Node erhält nur seine
  eigenen Targets und Credentials.
- **Datenfluss nach oben:** ein einziger Strom mit Sequenznummern für Messwerte und
  Inventaränderungen.
- **Ein Prozess je Node:** kein Redis, keine Worker. Messwerte bleiben auf dem Node, der sie abfragt
  (wie heute); Abfragen von RRD-Daten werden über das Mesh zu diesem Node geleitet. So verteilt sich
  die Schreiblast auf alle Nodes, und Messwerte laufen nicht über das WAN.
- **Feature-Trait mit festen Fähigkeiten:** Events abonnieren, RPC-Methoden mit benötigter Rolle
  anmelden, Handle auf den Zustandsspeicher. Kein Durchgriff auf Interna.
- **Eine Vertrauensquelle:** zentrale CA auf dem Hub oder extern (z. B. step-ca, Vault), Rollen im
  Zertifikat (siehe [mTLS & Berechtigungen](#5-mtls-und-berechtigungen)).
- **Alles Konfigurierbare in die TOML-Konfiguration**, nichts hartkodiert.

### Sind alle Funktionen sinnvoll?

| Funktion | Bewertung | Empfehlung |
| --- | --- | --- |
| SNMP-Polling, Discovery | Kernfunktion | Behalten, Szenarien als Daten |
| Mesh, Routing, mTLS, Store-and-Forward | Kernfunktion | Behalten, strikter umsetzen |
| TCP-Checks | Sinnvoll, bisher nur Beispiel | Behalten, ausbauen |
| NTP-Abfrage | Sinnvoll als Zeitabweichungs-Check (TLS, Zeitstempel) | Behalten, Server konfigurierbar |
| Metric-Store (RRD) | Sinnvoll und am richtigen Ort: lokal beim abfragenden Node verteilt die Schreiblast | Lokal behalten; nur die Prozesse je Store (eigenes Redis) entfallen |
| Inventory-Sync, Konfigurationsverteilung | Sinnvoll, falscher Ort | Auf den Hub |
| Icinga-Perfdata-Spool | Zentrale Funktion | Nur auf dem Hub |
| InfluxDB-Streamer, InfluxDB-Reste in internen Metriken | Laut TODO zum Entfernen | Durch einen Export nach ClickHouse ersetzen, Rest streichen |
| SSH-Feature | Deaktiviert, wirft beim Laden | Streichen, bis gebraucht |
| Worker-Prozesse, eigene Redis-Instanzen | Nur wegen PHP nötig | Entfällt |
| `enableFeature` per RPC | Sicherheitsrisiko | Streichen; Features nur per Konfiguration |
| `restart`, `connect`, `listen` per RPC | Sinnvoll für den Betrieb | Behalten, nur mit Admin-Rolle |
| `wait` per RPC | Testhilfe | Nur in Debug-Builds |
| Hersteller-Szenarien (z. B. Icom WMAC) | Sinnvoll, sehr speziell | Als optionale Szenario-Pakete |

---

## 3. Funktionsmatrix

Jede Funktion des Nodes und der Features hat ein Rust-Äquivalent; nur die Polling-Szenarien sind
echte Fleiß- und Risikoarbeit.

Aufwand: 🟢 gering · 🟡 mittel · 🔴 hoch · 🔵 entfällt / Vereinfachung

| Bereich | Heute (PHP) | Rust-Umsetzung | Aufwand | Anmerkung |
| --- | --- | --- | --- | --- |
| Daemon, Event-Loop | AMPHP + Revolt, simple-daemon, systemd | `tokio`, `sd-notify` | 🟢 gering | Echte Threads statt Single-Thread-Loop |
| CLI | getopt-php; daemon, connect, listen, disconnect, csr, sign, trust, certificate, rpc, metrics | `clap` | 🟢 gering | 1:1 übertragbar |
| PKI / CA | certificate-store, ext-openssl | `x509-cert` + `p256`, `rustls` (ring), `x509-parser` | 🟡 mittel | mTLS strikt umsetzen, siehe [mTLS & Berechtigungen](#5-mtls-und-berechtigungen) |
| RPC-Transport | jsonrpc + protocol-netstring über TLS und Unix-Socket | `tokio-rustls`, Netstring-Codec (`tokio-util`), `serde_json` | 🟢 gering | Wire-Protokoll kompatibel halten |
| Mesh-Routing | distance-router (Distance-Vector) | Eigene Implementierung | 🟢 gering | Wenige hundert Zeilen |
| Control-Socket, Admin-APIs | Unix-Socket; NodeApi, CaApi, NtpApi, WorkerApi | `tokio` UnixListener | 🟢 gering | Admin-API über TLS nur mit Berechtigung im Zertifikat |
| Worker-Prozesse | imedge-worker, JSON-RPC über stdin/stdout | Tokio-Tasks im selben Prozess | 🔵 entfällt | Nur noch optional zur Isolation |
| Feature-System | feature.php wird zur Laufzeit inkludiert, Aktivierung per Symlink | Trait `Feature` + Cargo-Features, optional externe Feature-Prozesse | 🟡 mittel | Größte Architekturänderung; kein Nachladen per RPC |
| Lokaler Zustand | Eigene Redis/Valkey-Instanz, Lua-Skripte (redis-tables), Streams, Pub/Sub | Embedded-Store (`redb` oder SQLite) + Changelog, Channels | 🟡 mittel | Siehe [Redis am Edge](#6-braucht-der-edge-redis) |
| Interne Metriken | InternalMetricsCollection, linux-health | `sysinfo`, `procfs` | 🟢 gering | |
| NTP | protocol-ntp (SNTP) | `sntpc` | 🟢 gering | |
| SNMP v1/v2c/v3 | Eigene Libs snmp, snmp-packet, snmp-engine inkl. USM | `async-snmp`; Alternative `snmp2` | 🟡 mittel | Crate jung, hinter eigenem Trait kapseln; Tests gegen echte Geräte |
| MIB-Parser | mib-parser (SMI), vom Node nicht genutzt | entfällt im Node; `mib-rs` nur bei Bedarf auf dem Hub | 🟢 gering | Szenarien enthalten numerische OIDs |
| SNMP-Discovery | UDP-Scan, ip-list-generator | `async-snmp` (ber/pdu, geteilter UDP-Socket), `ipnet` | 🟢–🟡 gering–mittel | Deutlich schneller als in PHP |
| SNMP-Polling | ~30 Szenario-Klassen (Interfaces, Sensoren, BGP, CDP, Entity, Storage …), Slot-Scheduler, DataMangler | Deklarative Szenarien (TOML/YAML) + generischer Poller | 🔴 hoch | Gerätewissen steckt im PHP-Code |
| Metrics-Feature | RRD über rrdcached/rrdtool, Perfdata-Spool-Receiver (Icinga), InfluxDB-Streamer | eigener rrdcached-Client, `reqwest` (ohne aws-lc) | 🟡 mittel | Lokal beim abfragenden Node (wie heute); Icinga-Ingest auf dem Hub |
| Inventory-Feature | Liest Redis-Streams, schreibt in zentrale SQL-DB, merkt Stream-Position je Node | `sqlx` | 🟡 mittel | Nur auf dem Hub |
| TCP-Feature | TCP-Checks | `tokio` TcpStream | 🟢 gering | Guter Pilot |
| SSH-Feature | SSH-Keyscan (derzeit deaktiviert) | `russh` | 🟢 gering | |
| Packaging | RPM, PHP 8.1+ aus REMI | Statisches Binary (musl), `cargo-generate-rpm`/deb | 🔵 Vereinfachung | Läuft auch auf ARM-Edge-Geräten |

---

## 4. Standard-Crates statt Eigenbau

Fast alle IMEdge-eigenen Bibliotheken lassen sich durch verbreitete Rust-Crates ersetzen; eigener
Code bleibt beim Routing, beim Wire-Protokoll und bei den Szenarien.

| IMEdge-Bibliothek | Standard-Crate | Hinweis |
| --- | --- | --- |
| snmp, snmp-packet, snmp-engine | [async-snmp](https://docs.rs/async-snmp) | v1/v2c/v3 mit USM, Tokio, geteilter UDP-Socket für viele Ziele; Backend `crypto-rustcrypto`. [snmp2](https://docs.rs/crate/snmp2/0.5.0/source/README.md) nur ohne MIB-Feature (das nutzt net-snmp) |
| mib-parser | entfällt im Node; [mib-rs](https://docs.rs/crate/mib-rs/latest) nur bei Bedarf | Der PHP-Node nutzt keinen MIB-Parser |
| rrdcached, rrd-structure | eigener Client (Textprotokoll); [rrdcached-client](https://www.github.com/SINTEF/rrdcached-client) als Vorlage | rrdcached-client ist klein und kaum verbreitet |
| async, simple-daemon, process-runner | `tokio` | inkl. `tokio::process` |
| jsonrpc | `jsonrpsee` oder dünne Schicht auf `serde_json` | Wire-Format kompatibel halten |
| protocol-netstring | `tokio-util` | Codec, wenige Zeilen |
| certificate-store | `x509-cert` + `p256` (RustCrypto, reines Rust), `x509-parser`; RSA-Bestand übergangsweise über `ring` | Kein OpenSSL; neue Schlüssel ECDSA |
| pdo, db-migration | `sqlx` | inkl. Migrationen |
| log | `tracing` | |
| systemd | `sd-notify` | |
| config, json, filesystem | `serde`, `toml`, `serde_json`, std | |
| ip-list-generator | `ipnet` | |
| protocol-ntp | `sntpc` | |
| ClickHouse-Export (ersetzt influxdb-streamer) | `reqwest` 0.13 ohne Standard-Features, TLS-Provider ring | Standard-Features ziehen aws-lc-rs an |
| redis-runner, redis-tables, redis-utils | entfallen | Embedded-Store, siehe [Redis am Edge](#6-braucht-der-edge-redis) |
| distance-router | – | Eigener Code, wenige hundert Zeilen |

> **Hinweis:** async-snmp ist jung und ändert seine API noch häufig (aktuell 0.18.x). Hinter einem
> eigenen Trait kapseln und vorab mit aufgezeichneten Walks der eigenen Geräte prüfen; so bleibt ein
> Wechsel auf einen Eigenbau möglich. Die vollständige Crate-Bewertung ohne native Abhängigkeiten
> steht in `imedge-zielarchitektur.md`, Abschnitt 9.

---

## 5. mTLS und Berechtigungen

Der PHP-Node nutzt mTLS, setzt es aber nicht konsequent um: Er prüft, ob ein Zertifikat von einer
vertrauten CA stammt, aber weder, zu welchem Node es gehört, noch was dieser Node darf. Befund aus
`src/Rpc/RpcConnections.php`:

| Befund im PHP-Code | Auswirkung |
| --- | --- |
| Ausgehend: eigenes Zertifikat (`withCertificate`), Gegenseite gegen Trust-Store geprüft (`withCaPath`) | ✅ mTLS-Grundprinzip vorhanden |
| Eingehend mit CA-signiertem Zertifikat: Client-Zertifikat wird verlangt und geprüft (`withPeerVerification`) | ✅ mTLS-Grundprinzip vorhanden |
| Beide Seiten `withoutPeerNameVerification()` | ⚠️ Jedes gültige Zertifikat derselben CA wird für jeden Node akzeptiert; nur mit `withPeerFingerprint` ist die Gegenseite fest gepinnt |
| Listener mit selbstsigniertem Zertifikat: `withoutPeerVerification()`, Ablehnung auskommentiert | ⚠️ Client-Prüfung abgeschaltet; die Verbindung scheitert erst danach beim Auslesen des Zertifikats und wird nach 5 s geschlossen |
| Jede eingehende Verbindung gilt als `CONTROL`; `NodeApi` wird immer registriert (`if (true \|\| …)`) | ⚠️ Wer ein gültiges Zertifikat hat, darf alle Admin-Funktionen |
| Erweiterung `NodeRpcAdminPermission` ist definiert, wird aber nirgends ausgewertet | ⚠️ Berechtigungen im Zertifikat existieren nur auf dem Papier |

**Umsetzung in Rust (einfacher und strikter)**

- **Eine feste TLS-Konfiguration für beide Richtungen:** `rustls` mit `WebPkiClientVerifier`; ein
  Client-Zertifikat ist immer Pflicht. Keine Sonderpfade für selbstsignierte Zertifikate.
- **Identität prüfen:** Die Node-UUID steht im Zertifikat (z. B. als URI-SAN `imedge:node:<uuid>`).
  Beim Verbinden wird die erwartete UUID verglichen, eingehend wird sie als Absender übernommen.
  Fingerprint-Pinning bleibt nur für das erste Bootstrapping.
- **Berechtigungen aus dem Zertifikat:** Eine eigene X.509-Erweiterung mit Rollen (`peer`,
  `control`, `admin`). Jeder RPC-Namespace deklariert die nötige Rolle; der Dispatcher prüft sie vor
  dem Aufruf. Ohne Rolle gibt es nur Routing und Basis-APIs.
- **Bootstrapping ohne Sonderfall:** Ein neuer Node startet mit einem einmaligen Enrollment-Token.
  Er sendet seinen CSR, die CA signiert ihn mit den gewünschten Rollen, danach gilt der Normalfall.
- **Kurze Laufzeiten und automatische Erneuerung:** Zertifikate z. B. 30–90 Tage gültig, Erneuerung
  über die bestehende Verbindung vor Ablauf. Sperren über eine Sperrliste, die die CA im Netz der
  Nodes verteilt.
- **Lokaler Admin-Zugang bleibt einfach:** Über den Unix-Socket mit Dateirechten (wie heute), ohne
  TLS.

> **Mischbetrieb:** Heutige PHP-Zertifikate tragen weder UUID noch Rollen. Für die Übergangszeit
> braucht der Rust-Node einen klar begrenzten Kompatibilitätsmodus: alte Zertifikate nur als `peer`
> ohne Admin-Rechte akzeptieren, mit Warnung im Log.

---

## 6. Braucht der Edge Redis?

In einer Rust-Implementierung nein. Redis löst heute vor allem Probleme des PHP-Prozessmodells;
übrig bleibt nur persistenter Zustand mit Änderungsprotokoll, und den deckt ein eingebetteter
Speicher ab.

| Zweck | Umsetzung heute | Rust-Ersatz |
| --- | --- | --- |
| Zustandstabellen | Geräte- und Inventardaten mit Checksummen, Lua-Skripte in redis-tables (setTable, setTableEntry, deleteTableEntry) | Tabellen im Embedded-Store |
| Change-Data-Capture | Jede Änderung landet atomar in einem Redis-Stream je Node (XADD) | Changelog-Tabelle mit fortlaufender Sequenznummer |
| Sync zur zentralen DB | inventory-feature liest per XREAD und speichert die Stream-Position je Node | RPC-Methode „Änderungen seit Sequenz N“ über den bestehenden Kanal |
| IPC | Pub/Sub zwischen Node, Workern und Features | `tokio` broadcast/mpsc im selben Prozess |
| RRD-Dateiinventar | RedisTables im metrics-feature | Tabelle im Embedded-Store |

**Warum das in PHP sinnvoll ist:** PHP hat keine Threads, also läuft Arbeit in getrennten Prozessen.
Die brauchen gemeinsamen Zustand, atomare Updates und einen Nachrichtenbus; Redis liefert alles drei
samt Persistenz.

**Vorschlag für Rust**

- Ein Trait `StateStore` mit Standard-Implementierung auf `redb` oder SQLite im WAL-Modus.
- Schreibvorgang = Tabellenänderung + Changelog-Eintrag in einer Transaktion; das ersetzt die
  Lua-Atomizität.
- Die Zentrale holt Änderungen per RPC ab (Pull mit Sequenznummer); bei Verbindungsverlust puffert
  der Edge lokal.
- Vorteile: kein zweiter Dienst, kein eigener Socket, keine Lua-Skripte, weniger RAM und weniger
  Angriffsfläche.
- Redis nur behalten, wenn zentrale Komponenten weiter direkt die Streams der Nodes lesen sollen;
  dann als optionales Backend hinter demselben Trait.

---

## 7. Weitere Verbesserungsvorschläge

Jede dieser Änderungen macht den Rust-Node einfacher oder robuster als das PHP-Original und wird
beim Rewrite direkt umgesetzt.

| Vorschlag | Heute | Nutzen |
| --- | --- | --- |
| Szenarien als Daten statt Code | Jede Abfrage ist eine PHP-Klasse (PollInterfaceTraffic, PollBgp4Peers …) | Neue Geräte ohne Release; Szenarien von Nutzern erweiterbar |
| Statisches Feature-Modell + RPC für externe Features | feature.php wird zur Laufzeit inkludiert | Typsicherheit im Kern; externe Features in beliebiger Sprache |
| Eine Konfigurationsdatei (TOML) | JSON je Feature + Symlink-Verzeichnis | Einfacher zu verwalten und zu validieren |
| Store-and-Forward | Redis-Streams, Pull durch inventory-feature | Mit Sequenznummern, Backpressure und LZ4-Kompression (lz4_flex, reines Rust) robuster bei schlechten WAN-Leitungen |
| Zusätzliche Exportwege für Metriken | metrics-feature schreibt RRD lokal über rrdcached | RRD lokal bleibt der Standard (verteilt die Last); optional zusätzlich Export nach ClickHouse |
| Inventory-Sync zentral | inventory-feature läuft als Node-Feature mit DB-Zugang | Edge-Nodes brauchen keine DB-Zugangsdaten |
| Observability | Interne Metriken + Log-API | `tracing`, Prometheus-Endpoint, strukturierte Logs |
| Strikte mTLS-Prüfung | Kein Namensabgleich, Sonderpfad für selbstsignierte Zertifikate | Nur der erwartete Node wird akzeptiert, ein einziger Codepfad |
| Rollen im Zertifikat | Jede eingehende Verbindung darf alles, `NodeRpcAdminPermission` ungenutzt | Admin-Funktionen nur für berechtigte Nodes |
| Zertifikatsrotation | CSR/Sign/Trust manuell über CLI | Enrollment-Token, kurze Laufzeiten, automatische Erneuerung |
| Ein Prozess statt Worker | imedge-worker-Kindprozesse mit JSON-RPC über stdin/stdout | Weniger IPC-Code, einfacheres Debugging |
| Kein Redis am Edge | Eigene Redis-Instanz, Lua-Skripte | Ein Dienst weniger, siehe [Redis am Edge](#6-braucht-der-edge-redis) |
| SNMPv3 als Standard | v1/v2c/v3 unterstützt | Keine Community-Strings im Klartext |
| SNMP-Walks als Test-Fixtures | Kaum Tests (`tests/` im Node leer) | Regressionstests für Geräteeigenheiten und den PHP/Rust-Vergleich |

---

## 8. Rust-Architektur und Migrationspfad

Ein Cargo-Workspace mit einem Binary und getrennten Crates; die Migration läuft schrittweise im
Mischbetrieb, weil alles über JSON-RPC kommuniziert.

**Crate-Aufteilung**

| Crate | Inhalt |
| --- | --- |
| `imedge-node` | Binary: CLI, Daemon, Start der Features |
| `imedge-core` | Trait `Feature`, Event-Bus, Konfiguration, Node-Identität |
| `imedge-rpc` | Netstring-Codec, JSON-RPC, TLS-Verbindungen, Distance-Vector-Routing |
| `imedge-pki` | CA, CSR, Signieren, Trust-Store, Rollen-Erweiterung, Enrollment, Erneuerung |
| `imedge-store` | Trait `StateStore`, Embedded-Backend, Changelog |
| `imedge-snmp` | Dünne Schicht über async-snmp, Szenario-Engine |
| `feature-*` | snmp, tcp, metrics (Edge); inventory, icinga, metrics (Hub); als Cargo-Features ein- und abschaltbar |

Zwei Build-Profile aus demselben Workspace: `edge` (schlankes Binary ohne Hub-Features) und `hub`
(alle Features).

**Migrationsschritte**

Der ausführliche Migrationsplan mit zwölf Schritten, Abnahmekriterien und Rückwegen steht in
`imedge-zielarchitektur.md`, Abschnitt 12.

**Risiken**

- Geräteeigenheiten stecken implizit in den PHP-Szenarien und DataManglern und gehen beim Portieren
  leicht verloren.
- Das Upstream-Projekt ist noch vor der ersten Alpha und ändert sich laufend; ein Fork läuft schnell
  auseinander. Abstimmung mit den Maintainern (Würth Phoenix) ist sinnvoll.
- Protokollkompatibilität ist nur gesichert, solange das Wire-Protokoll dokumentiert ist und
  mitgetestet wird.
- Die strengere mTLS-Prüfung lehnt PHP-Zertifikate ohne UUID und Rollen ab, solange der
  Kompatibilitätsmodus fehlt; die Zertifikate müssen vor Ende des Mischbetriebs neu ausgestellt
  werden.

---

## 9. Referenzstand der analysierten Repos

Alle Aussagen beziehen sich auf die unten genannten Commits (Branch `main`, abgerufen und am
18.11.2026 erneut geprüft: keine neueren Commits). Der Link „seitdem“ zeigt alle Änderungen, die
nach der Analyse hinzugekommen sind.

| Repo | Inhalt | Analysierter Commit | Commit-Datum | Neuestes Tag | Stand zum Tag | Änderungen |
| --- | --- | --- | --- | --- | --- | --- |
| [node](https://github.com/im-edge/node) | Node-Kern: Daemon, RPC, Routing, PKI, Feature-System | [`65f829b`](https://github.com/im-edge/node/tree/65f829b619116f7222462ac087e53e822fb4b3f8) | 2026-05-26 | [`v0.20.0-rc2`](https://github.com/im-edge/node/tree/v0.20.0-rc2) (2026-05-26) | Tag + 1 Commit | [seitdem](https://github.com/im-edge/node/compare/65f829b619116f7222462ac087e53e822fb4b3f8...main) |
| [snmp-feature](https://github.com/im-edge/snmp-feature) | SNMP-Polling, Szenarien, Discovery | [`e264775`](https://github.com/im-edge/snmp-feature/tree/e2647753a87211ed5b7c6851955d05b6f69ea66b) | 2026-05-26 | [`v0.20.0-rc3`](https://github.com/im-edge/snmp-feature/tree/v0.20.0-rc3) (2026-05-26) | = Tag | [seitdem](https://github.com/im-edge/snmp-feature/compare/e2647753a87211ed5b7c6851955d05b6f69ea66b...main) |
| [metrics-feature](https://github.com/im-edge/metrics-feature) | Metric-Stores, RRD, Icinga-Ingest, Export | [`46e7280`](https://github.com/im-edge/metrics-feature/tree/46e72805570fba3fac204d2de728b29a122b17a1) | 2026-05-28 | [`v0.30.0-rc3`](https://github.com/im-edge/metrics-feature/tree/v0.30.0-rc3) (2026-05-28) | = Tag | [seitdem](https://github.com/im-edge/metrics-feature/compare/46e72805570fba3fac204d2de728b29a122b17a1...main) |
| [inventory-feature](https://github.com/im-edge/inventory-feature) | DB-Abgleich, Konfigurationsverteilung, DB-Schema | [`5701d2b`](https://github.com/im-edge/inventory-feature/tree/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5) | 2026-09-18 | [`v0.20.0`](https://github.com/im-edge/inventory-feature/tree/v0.20.0) (2026-09-15) | Tag + 1 Commit | [seitdem](https://github.com/im-edge/inventory-feature/compare/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5...main) |
| [tcp-feature](https://github.com/im-edge/tcp-feature) | TCP-Checks | [`c069774`](https://github.com/im-edge/tcp-feature/tree/c06977481092b116541cd2e8ece9bd8adf60fdb8) | 2025-01-17 | [`v0.7.0`](https://github.com/im-edge/tcp-feature/tree/v0.7.0) (2025-01-17) | = Tag | [seitdem](https://github.com/im-edge/tcp-feature/compare/c06977481092b116541cd2e8ece9bd8adf60fdb8...main) |
| [ssh-feature](https://github.com/im-edge/ssh-feature) | SSH-Keyscan (deaktiviert) | [`e0bcb04`](https://github.com/im-edge/ssh-feature/tree/e0bcb0447f39234fc3d1665cba5500da72365165) | 2024-10-28 | [`v0.3.0`](https://github.com/im-edge/ssh-feature/tree/v0.3.0) (2024-10-28) | = Tag | [seitdem](https://github.com/im-edge/ssh-feature/compare/e0bcb0447f39234fc3d1665cba5500da72365165...main) |
| [snmp](https://github.com/im-edge/snmp) | SNMP-Nachrichten, PDUs, USM | [`5ff656d`](https://github.com/im-edge/snmp/tree/5ff656de00e3e12c48accb400de480a6b6ecd6e7) | 2025-04-22 | [`v0.4.0`](https://github.com/im-edge/snmp/tree/v0.4.0) (2025-03-03) | Tag + 30 Commits | [seitdem](https://github.com/im-edge/snmp/compare/5ff656de00e3e12c48accb400de480a6b6ecd6e7...main) |
| [snmp-engine](https://github.com/im-edge/snmp-engine) | SNMP-Engine, Dispatcher, Poller | [`329c1e4`](https://github.com/im-edge/snmp-engine/tree/329c1e487cfd7bb4da285ca6f3a650600bea5136) | 2026-04-02 | [`v0.1.0`](https://github.com/im-edge/snmp-engine/tree/v0.1.0) (2026-03-26) | Tag + 1 Commit | [seitdem](https://github.com/im-edge/snmp-engine/compare/329c1e487cfd7bb4da285ca6f3a650600bea5136...main) |
| [redis-tables](https://github.com/im-edge/redis-tables) | Zustandstabellen und Änderungsstrom (Lua) | [`c9706a1`](https://github.com/im-edge/redis-tables/tree/c9706a159847cc83a3ebcba04894d97e87728494) | 2026-05-19 | [`v0.10.1`](https://github.com/im-edge/redis-tables/tree/v0.10.1) (2026-05-19) | = Tag | [seitdem](https://github.com/im-edge/redis-tables/compare/c9706a159847cc83a3ebcba04894d97e87728494...main) |
| [jsonrpc](https://github.com/im-edge/jsonrpc) | JSON-RPC-Protokoll | [`61d95f6`](https://github.com/im-edge/jsonrpc/tree/61d95f6de9ea48161be3a552fc6165e1b656691f) | 2025-08-11 | [`v0.8.0`](https://github.com/im-edge/jsonrpc/tree/v0.8.0) (2025-08-11) | = Tag | [seitdem](https://github.com/im-edge/jsonrpc/compare/61d95f6de9ea48161be3a552fc6165e1b656691f...main) |
| [distance-router](https://github.com/im-edge/distance-router) | Mesh-Routing | [`3a80f02`](https://github.com/im-edge/distance-router/tree/3a80f024c7d080991b69f41f8f343c480d46a9f9) | 2024-10-27 | [`v0.3.1`](https://github.com/im-edge/distance-router/tree/v0.3.1) (2024-10-27) | = Tag | [seitdem](https://github.com/im-edge/distance-router/compare/3a80f024c7d080991b69f41f8f343c480d46a9f9...main) |
| [inventory](https://github.com/im-edge/inventory) | Inventar-DTOs und Verträge | [`a2b6b6a`](https://github.com/im-edge/inventory/tree/a2b6b6abc65180390afa6e2978e956f076ed94aa) | 2025-04-02 | [`v0.6.0`](https://github.com/im-edge/inventory/tree/v0.6.0) (2025-04-02) | = Tag | [seitdem](https://github.com/im-edge/inventory/compare/a2b6b6abc65180390afa6e2978e956f076ed94aa...main) |
| [metrics](https://github.com/im-edge/metrics) | Metrik-DTOs und Verträge | [`5df8bb5`](https://github.com/im-edge/metrics/tree/5df8bb55957b6be32cb6f0e377497cd664380f12) | 2026-05-19 | [`v0.5.0`](https://github.com/im-edge/metrics/tree/v0.5.0) (2025-04-02) | Tag + 1 Commit | [seitdem](https://github.com/im-edge/metrics/compare/5df8bb55957b6be32cb6f0e377497cd664380f12...main) |
| [icingaweb2-module-imedge](https://github.com/im-edge/icingaweb2-module-imedge) | Web-Modul (nur Außenschnittstellen ermittelt) | [`30a3efb`](https://github.com/im-edge/icingaweb2-module-imedge/tree/30a3efbc4b4f4c373bad20ad17e23ab85d359e27) | 2026-09-18 | [`v0.20.0-rc8`](https://github.com/im-edge/icingaweb2-module-imedge/tree/v0.20.0-rc8) (2026-09-15) | Tag + 11 Commits | [seitdem](https://github.com/im-edge/icingaweb2-module-imedge/compare/30a3efbc4b4f4c373bad20ad17e23ab85d359e27...main) |
| [web-rpc](https://github.com/im-edge/web-rpc) | RPC-Client des Web-Moduls | [`129fcb1`](https://github.com/im-edge/web-rpc/tree/129fcb129755581c57e703e8b351e73cee8f85a8) | 2025-03-21 | [`v0.4.0`](https://github.com/im-edge/web-rpc/tree/v0.4.0) (2025-03-21) | = Tag | [seitdem](https://github.com/im-edge/web-rpc/compare/129fcb129755581c57e703e8b351e73cee8f85a8...main) |
| [web-grapher](https://github.com/im-edge/web-grapher) | Grapher (nur Außenschnittstellen ermittelt) | [`6395269`](https://github.com/im-edge/web-grapher/tree/6395269caf97c4fc0fcd29dc8b435f52a7dd43d5) | 2026-06-19 | [`v0.12.0`](https://github.com/im-edge/web-grapher/tree/v0.12.0) (2026-06-19) | = Tag | [seitdem](https://github.com/im-edge/web-grapher/compare/6395269caf97c4fc0fcd29dc8b435f52a7dd43d5...main) |
| [web-device](https://github.com/im-edge/web-device) | Geräteansicht (nur Außenschnittstellen ermittelt) | [`1cd95de`](https://github.com/im-edge/web-device/tree/1cd95deb3e1af57a19874f1c9cd636e4b8910932) | 2026-05-26 | [`v0.8.0`](https://github.com/im-edge/web-device/tree/v0.8.0) (2026-05-26) | = Tag | [seitdem](https://github.com/im-edge/web-device/compare/1cd95deb3e1af57a19874f1c9cd636e4b8910932...main) |
| [web-data](https://github.com/im-edge/web-data) | Datenimport (nur Außenschnittstellen ermittelt) | [`15b2754`](https://github.com/im-edge/web-data/tree/15b275480dfee11aa12695d36ce2b2314c45a998) | 2026-09-18 | [`v0.14.2`](https://github.com/im-edge/web-data/tree/v0.14.2) (2026-09-18) | = Tag | [seitdem](https://github.com/im-edge/web-data/compare/15b275480dfee11aa12695d36ce2b2314c45a998...main) |

**Hinweise zum Stand:** „= Tag“ heißt, der analysierte Commit ist genau das neueste Tag; „Tag + n
Commits“ heißt, `main` enthält n Commits nach dem Tag. Die Installationsanleitung im README von node
verweist noch auf v0.12.0, die aktuellen Tags liegen bei v0.20.0 (Release-Kandidaten) bzw.
v0.30.0-rc3 für metrics-feature. Das Repo snmp hat einen zweiten Branch
[`feature/use-dsx-asn1`](https://github.com/im-edge/snmp/tree/feature/use-dsx-asn1) (Stand
02.06.2025, nicht in `main`), der USM und SNMPv3-Nachrichten auf eine andere ASN.1-Implementierung
umstellt; für Rust ohne Belang, aber ein Zeichen laufender Arbeit am SNMPv3-Teil. Die
Organisationsseite nennt 54 Repos, sichtbar sind 51; drei sind vermutlich privat.

Nicht im Detail analysiert, aber Teil der Organisation:
[alle Repos von im-edge](https://github.com/im-edge). Neue Repos, besonders neue `*-feature`-Repos,
dort prüfen.

### Wichtige Dateien (Permalinks auf den analysierten Stand)

| Datei | Relevant für |
| --- | --- |
| [`node/src/Rpc/RpcConnections.php`](https://github.com/im-edge/node/blob/65f829b619116f7222462ac087e53e822fb4b3f8/src/Rpc/RpcConnections.php) | mTLS-Konfiguration, Peer-Typen, Verbindungsaufbau |
| [`node/src/Rpc/Api/NodeApi.php`](https://github.com/im-edge/node/blob/65f829b619116f7222462ac087e53e822fb4b3f8/src/Rpc/Api/NodeApi.php) | Node-RPC inkl. `streamDbChanges`, `getDbStream`, `enableFeature` |
| [`node/src/Features.php`](https://github.com/im-edge/node/blob/65f829b619116f7222462ac087e53e822fb4b3f8/src/Features.php) | Feature-Laden und -Aktivierung |
| [`node/src/NodeRunner.php`](https://github.com/im-edge/node/blob/65f829b619116f7222462ac087e53e822fb4b3f8/src/NodeRunner.php) | Start, CA, Redis, Komponenten |
| [`snmp-feature/data/scenarios.json`](https://github.com/im-edge/snmp-feature/blob/e2647753a87211ed5b7c6851955d05b6f69ea66b/data/scenarios.json) | Szenario-Definitionen (25) |
| [`snmp-feature/src/Scenario`](https://github.com/im-edge/snmp-feature/tree/e2647753a87211ed5b7c6851955d05b6f69ea66b/src/Scenario) | Szenario-Klassen (PHP) |
| [`snmp-feature/src/SnmpApi.php`](https://github.com/im-edge/snmp-feature/blob/e2647753a87211ed5b7c6851955d05b6f69ea66b/src/SnmpApi.php) | SNMP-RPC inkl. Discovery |
| [`snmp-feature/src/Polling/Worker/ResultHandler/ScenarioResultProcessor.php`](https://github.com/im-edge/snmp-feature/blob/e2647753a87211ed5b7c6851955d05b6f69ea66b/src/Polling/Worker/ResultHandler/ScenarioResultProcessor.php) | Ergebnisse → Zustandstabellen |
| [`snmp/src/Usm/SnmpPrivProtocol.php`](https://github.com/im-edge/snmp/blob/5ff656de00e3e12c48accb400de480a6b6ecd6e7/src/Usm/SnmpPrivProtocol.php) | Privacy-Protokolle inkl. AES-192C/256C |
| [`snmp/src/Usm/SnmpAuthProtocol.php`](https://github.com/im-edge/snmp/blob/5ff656de00e3e12c48accb400de480a6b6ecd6e7/src/Usm/SnmpAuthProtocol.php) | Auth-Protokolle |
| [`metrics-feature/src/MetricStoreRunner.php`](https://github.com/im-edge/metrics-feature/blob/46e72805570fba3fac204d2de728b29a122b17a1/src/MetricStoreRunner.php) | Prozesse je Metric-Store |
| [`metrics-feature/src/Api/StoreApi/RrdApi.php`](https://github.com/im-edge/metrics-feature/blob/46e72805570fba3fac204d2de728b29a122b17a1/src/Api/StoreApi/RrdApi.php) | RRD-RPC |
| [`inventory-feature/src/DbStreamWriter.php`](https://github.com/im-edge/inventory-feature/blob/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5/src/DbStreamWriter.php) | Änderungen → MySQL (zeilenweise) |
| [`inventory-feature/src/SnmpFeatureLoader.php`](https://github.com/im-edge/inventory-feature/blob/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5/src/SnmpFeatureLoader.php) | Credentials und Targets je Node aus der DB |
| [`inventory-feature/schema/mysql.sql`](https://github.com/im-edge/inventory-feature/blob/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5/schema/mysql.sql) | Zentrales DB-Schema |
| [`inventory-feature/schema/mysql-migrations`](https://github.com/im-edge/inventory-feature/tree/5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5/schema/mysql-migrations) | DB-Migrationen |
| [`web-rpc/src/IMEdgeClient.php`](https://github.com/im-edge/web-rpc/blob/129fcb129755581c57e703e8b351e73cee8f85a8/src/IMEdgeClient.php) | Unix-Socket-Client des Web-Moduls |
| [`icingaweb2-module-imedge/library/Imedge/Config/Defaults.php`](https://github.com/im-edge/icingaweb2-module-imedge/blob/30a3efbc4b4f4c373bad20ad17e23ab85d359e27/library/Imedge/Config/Defaults.php) | Socket-Pfad `/run/imedge/node.sock` |
| [`icingaweb2-module-imedge/application/controllers/RestApiMethods.php`](https://github.com/im-edge/icingaweb2-module-imedge/blob/30a3efbc4b4f4c373bad20ad17e23ab85d359e27/application/controllers/RestApiMethods.php) | JSON-API mit Bearer-Token |
| [`icingaweb2-module-imedge/application/controllers/GrafanaController.php`](https://github.com/im-edge/icingaweb2-module-imedge/blob/30a3efbc4b4f4c373bad20ad17e23ab85d359e27/application/controllers/GrafanaController.php) | Grafana-Endpunkte |

### Neue Funktionen nachholen

1. **Änderungen sichten:** je Repo den Link „seitdem“ öffnen. Leer bedeutet: nichts nachzuholen.
   Neue Releases zeigt die Tag-Seite des Repos (`https://github.com/im-edge/<repo>/tags`); ein
   neueres Tag als in der Tabelle bedeutet ein neues Release.
2. **Gezielt prüfen**, weil diese Stellen die Zielarchitektur direkt betreffen:

| Was | Wo | Auswirkung |
| --- | --- | --- |
| Neue oder geänderte Szenarien | `snmp-feature/data/scenarios.json`, `snmp-feature/src/Scenario/` | Szenario-Definitionen übernehmen, Tabellenabbildung im Repository-Adapter ergänzen |
| Neue RPC-Methoden | `#[ApiMethod]` in allen Repos | Management-Port und Compat-RPC-Adapter ergänzen |
| Neue RPC-Aufrufe des Web-Moduls | `icingaweb2-module-imedge`, `web-*` | Compat-RPC-Vertrag erweitern |
| Neue DB-Migrationen | `inventory-feature/schema/mysql-migrations/upgrade_N.sql` | Migration übernehmen, Repository-Adapter anpassen |
| Neue SNMP-Protokollvarianten | `snmp/src/Usm/`, `snmp-engine/src/` | SnmpPort-Adapter prüfen |
| Neue Features | neue `*-feature`-Repos | Anwendungsfall, Port und Adapter je Funktion; Rolle (Edge/Hub) festlegen |

3. **Lokal vergleichen** (nach einem vollständigen Klon):

```bash
git -C snmp-feature diff e264775..origin/main -- data/scenarios.json src/Scenario
git -C node log --oneline 65f829b..origin/main
grep -rn "#\[ApiMethod\]" -A1 */src | grep function    # aktuelle RPC-Methoden
```

4. Diese Tabelle danach auf den neuen Commit und das neue Tag setzen, damit der nächste Abgleich
   wieder vom richtigen Stand ausgeht.

---

**Quellen:** [github.com/im-edge](https://github.com/im-edge) ·
[async-snmp](https://docs.rs/async-snmp) ·
[snmp2](https://docs.rs/crate/snmp2/0.5.0/source/README.md) ·
[mib-rs](https://docs.rs/crate/mib-rs/latest) ·
[rrdcached-client](https://www.github.com/SINTEF/rrdcached-client)

*Schätzungen sind Größenordnungen auf Basis einer Code-Durchsicht, nicht gebaut oder getestet.*
