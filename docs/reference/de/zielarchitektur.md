# IMEdge in Rust: Hexagonale Zielarchitektur und Bruchanalyse

Stand 18.11.2026 · [Analysierte Commits](#14-referenzstand-der-analysierten-repos) · Grundlage: Code
von node, snmp-, metrics-, inventory-feature, den SNMP-Bibliotheken sowie icingaweb2-module-imedge,
web-rpc und web-grapher (nur zur Ermittlung der heutigen Außenschnittstellen)

**Inhalt:** [Ergebnis](#1-ergebnis) · [Anforderungen](#2-anforderungen) · Klärungsbedarf (Abschnitt
2) · [Zielarchitektur](#3-zielarchitektur) · [Ports](#4-ports) · [Adapter](#5-adapter) ·
[Rollen](#6-rollen-als-zusammenstellung-von-adaptern) · [Funktionsabdeckung](#7-funktionsabdeckung)
· [Performance](#8-performance) · [Crate-Auswahl](#9-crate-auswahl) · Erweiterbarkeit (Abschnitt 10)
· [Bruchanalyse](#11-bruchanalyse-heute-vs-ziel) · [Migrationsplan](#12-migrationsplan) ·
[Offene Punkte](#13-offene-punkte) · [Referenzstand](#14-referenzstand-der-analysierten-repos)

---

## 1. Ergebnis

Die hexagonale Zielarchitektur bricht nach außen nicht, wenn drei Kompatibilitätsadapter
mitgeliefert werden: das heutige JSON-RPC über `/run/imedge/node.sock`, das heutige MySQL-Schema und
das Format der Stream-Positionen. Intern ändert sich fast alles: kein Redis, keine Worker-Prozesse,
keine zur Laufzeit geladenen Features, und der Domänenkern kennt weder Icinga Web 2 noch MySQL noch
Redis.

- **Bleibt kompatibel:** alle RPC-Methoden, die das Web-Modul heute aufruft (31 per Code-Suche
  gefunden); das zentrale DB-Schema (39 Tabellen); RRD-Dateien und rrdcached; das Mesh-Protokoll
  zwischen Nodes.
- **Bricht bewusst:** Feature-Aktivierung per RPC (`enableFeature`, vom Web-Modul nicht genutzt),
  Feature-Konfiguration als JSON-Dateien (Migrationswerkzeug nötig), Zertifikate ohne Node-UUID und
  Rollen (Übergangsmodus nötig).
- **Durchsatz bleibt erhalten:** Messwerte werden wie heute lokal auf dem abfragenden Node
  gespeichert, aber ohne JSON, Redis und Lua im Pfad; der Abfragepfad nutzt alle Kerne
  ([Durchsatz](#durchsatz-sehr-viele-metriken-in-kurzer-zeit)).
- **Fast vollständig in Rust:** Alle Bereiche außer der TLS-Kryptografie sind in reinem Rust
  umsetzbar. Für TLS gibt es noch keinen produktionsreifen reinen Rust-Provider; dort wird *ring*
  genutzt (überwiegend Rust und Assembler, wenig C). rrdtool und rrdcached bleiben externe Programme
  auf dem Hub ([Crate-Auswahl](#9-crate-auswahl)).
- **Noch offen:** vier aus dem Code abgeleitete Anforderungen (Mandanten, Schutz der
  SNMP-Zugangsdaten, Plattformen, RSA-Bestand) und zehn Entscheidungen K2–K10, K12 (K1 und K11 sind
  entschieden) (Klärungsbedarf (Abschnitt 2)).
- **Erweiterbar:** Mit einem protokollneutralen Szenario-Modell lassen sich weitere Techniken als
  Adapter anbinden, z. B. gNMI, Traps, Syslog, ICMP, Redfish und Flows; fast alle mit Rust-Crates
  ohne C-Code (Erweiterbarkeit (Abschnitt 10)).
- **Neu:** eine eigene, von Icinga Web 2 unabhängige API (REST mit OpenAPI) als gleichwertiger
  Adapter. Icinga Web 2 wird damit zu einem Client unter mehreren.

---

## 2. Anforderungen

| # | Anforderung | Prüfung |
| --- | --- | --- |
| A1 | SNMP mit allen heutigen Varianten bleibt erhalten | [Funktionsabdeckung](#7-funktionsabdeckung), Vertragstests gegen aufgezeichnete Walks |
| A2 | Metriken bleiben erhalten (RRD, Icinga-Perfdata, Icinga-API-Stream, Export) | Funktionsabdeckung, RRD-Dateien bitgleich lesbar |
| A3 | Inventar bleibt erhalten (Sammeln, Abgleich, Konfigurationsverteilung) | Funktionsabdeckung, identische DB-Inhalte im Parallelbetrieb |
| A4 | Leistung identisch oder besser | [Performance](#8-performance): Benchmark gegen PHP-Basislinie als CI-Gate |
| A5 | Hexagonale Architektur: Kern ohne Infrastrukturabhängigkeiten | Kern-Crates ohne tokio, sqlx, async-snmp; per `cargo deny`/Abhängigkeitsprüfung erzwungen |
| A6 | Nutzung von außen abstrakt, Icinga Web 2 nur als Adapter | Management-Port ohne Icinga-Begriffe; Icinga-Web-Kompatibilität als eigener Adapter |
| A7 | Keine Systembibliotheken wie OpenSSL; Rust vor C/C++, mitkompilierter C-Code nur wo nötig (Entscheidung K1) | `cargo deny` mit Sperrliste, statischer musl-Build mit `ldd`-Prüfung im CI; Details in [Crate-Auswahl](#9-crate-auswahl) |

### Fehlende Anforderungen und Klärungsbedarf

Die Anforderungen A1–A7 decken Funktion, Leistung und Struktur ab. Es fehlen Anforderungen zu
Mandanten, Sicherheit, Mengengerüst, Betrieb und Recht. Einige davon ergeben sich aus dem Code und
sind gesetzt, andere brauchen eine Entscheidung.

**Aus dem Code abgeleitet (neu aufgenommen)**

| # | Anforderung | Herkunft |
| --- | --- | --- |
| A8 | Mandantenfähigkeit bleibt erhalten: `tenant_uuid` in Inventar, Konfigurationsverteilung, API und Berechtigungen | Tabelle `tenant` und `tenant_uuid`-Spalten, eingeführt mit inventory-feature v0.20.0 (Migration `upgrade_14.sql`, 03.09.2026) |
| A9 | SNMP-Zugangsdaten werden geschützt übertragen und gespeichert | `snmp_credential.auth_key`, `priv_key` und Community (`security_name`) liegen heute im Klartext als `VARCHAR` in der zentralen DB und werden an Edge-Nodes verteilt |
| A10 | Gleiche Plattformen wie heute: RHEL/Alma/Rocky 8 und 9, RPM-Pakete, systemd | README von node |
| A11 | Bestehende RSA-Zertifikate und die vorhandene CA bleiben nutzbar | PHP-CA erzeugt RSA-Schlüssel (`certificate-store`, `OPENSSL_KEYTYPE_RSA`) |

**Braucht eine Entscheidung**

| # | Frage | Warum sie die Architektur betrifft |
| --- | --- | --- |
| K1 | ✅ **Entschieden (18.11.2026):** keine Systembibliotheken; mitkompilierter, statisch gelinkter C-Code ist erlaubt. **Rust-Implementierungen werden C/C++ vorgezogen, wo möglich** | Stufe 0 bevorzugt, Stufe 1 nur wo keine produktionsreife Rust-Lösung existiert, Stufe 2 ausgeschlossen; siehe [Crate-Auswahl](#9-crate-auswahl) |
| K2 | ✅ **Entschieden (18.11.2026):** Nein, keine FIPS-Validierung; Rust-Krypto (ring, RustCrypto), alle SNMP-Verfahren nach G-2 bleiben. Ursprüngliche Frage: Werden FIPS-zertifizierte Kryptoverfahren verlangt? | FIPS ginge nur mit aws-lc-rs (komplette C-Bibliothek, beim Build zusätzlich CMake und Go) und widerspricht damit der Rust-Präferenz aus K1. Aber: Im FIPS-Modus lehnt async-snmp MD5, DES und 3DES ab; Geräte, die nur diese Verfahren können, wären dann nicht mehr abfragbar (Konflikt mit A1) |
| K3 | ✅ **Entschieden (18.11.2026):** Mittel: ~2.000 Targets je Edge, ~100 Edges je Hub, ~1.000 Änderungen/s am Hub, 72 h Offline-Puffer (Q-6). Ursprüngliche Frage: Mengengerüst: Targets je Edge, Edges je Hub, Änderungen pro Sekunde, Offline-Dauer, die ein Edge puffern muss | Grundlage für Benchmarks (A4), Puffergröße und Scheduler-Auslegung |
| K4 | ✅ **Entschieden (18.11.2026):** Nein, später; ein Hub, Edges puffern bei Ausfall. Ursprüngliche Frage: Hochverfügbarkeit des Hubs nötig? | Heute verhindert eine DB-Sperre parallele Instanzen; HA bräuchte Leader-Wahl oder aktive/passive Umschaltung |
| K5 | ✅ **Entschieden (18.11.2026):** Rust-Hub mit eingebetteter SQLite-Datenbank und eigenem Schema (kein Datenbankserver; SQLite als zweite C-Ausnahme neben ring); die MySQL-DB eines PHP-Hubs wird beim Umstieg einmalig importiert und bleibt unverändert ([DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md)). **Ergänzt (19.11.2026):** Optional läuft der Hub auf der MySQL-/MariaDB-DB des PHP-Hubs mit unverändertem Schema, damit Icinga Web 2 weiter direkt darauf zugreift ([DAT-mysql-mode-ends-with-rest](../../adr/DAT-mysql-mode-ends-with-rest.md), abgelöst durch [DAT-mysql-mode-ends-with-rest](../../adr/DAT-mysql-mode-ends-with-rest.md)). Ursprüngliche Frage: Welche Datenbanken? Nur MySQL/MariaDB (heute) oder zusätzlich PostgreSQL? Welche Versionen? | Umfang des Repository-Adapters und der Migrationen |
| K6 | ✅ **Entschieden (19.11.2026, ersetzt 18.11.2026):** Zwei Stufen: In Stufe 1 werden nur die Edge-Nodes Rust und sprechen mit dem unveränderten PHP-Hub; sie werden einzeln umgestellt, jeder mit eigenem Rückweg ([OPS-edges-switch-one-by-one](../../adr/OPS-edges-switch-one-by-one.md)). In Stufe 2 folgt der Rust-Hub, der nur Rust-Nodes bedient; das Web-Modul bleibt beim direkten DB-Zugriff (MySQL-Modus des Hubs). Ursprüngliche Frage: Wie lange läuft der Mischbetrieb PHP/Rust, und bleibt Icinga Web 2 dauerhaft Client?| Lebensdauer von Compat-RPC und eingefrorenem DB-Schema |
| K7 | ✅ **Entschieden (18.11.2026):** Beitrag zum Upstream; die Lizenz wird mit dem Upstream-Autor geklärt, bevor Artefakte übernommen werden. Ursprüngliche Frage: Lizenz und Verhältnis zum Upstream: node, snmp-feature, metrics-feature und inventory-feature enthalten keine Lizenzdatei (snmp und das Web-Modul sind MIT). Neuentwicklung, Fork oder Beitrag zum Upstream? | Übernahme von `scenarios.json`, DB-Schema und Protokolldetails ist ohne geklärte Lizenz rechtlich unsicher |
| K8 | ✅ **Entschieden (18.11.2026):** Ja, Teil der Migration: Edge empfängt, Hub leitet an die Icinga-API weiter, REST liefert die letzten Traps (G-10). Ursprüngliche Frage: Traps/Informs empfangen: gewünscht oder bewusst nicht? | Heute nicht vorhanden; mit async-snmp als Adapter leicht nachrüstbar |
| K9 | ✅ **Entschieden (18.11.2026):** Aktuelles stable über rustup, MSRV = stable minus zwei ([OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md)). Ursprüngliche Frage: Rust-Toolchain-Politik (MSRV) | sqlx 0.9 verlangt Rust 1.94; Distributionspakete hinken oft hinterher |
| K11 | ✅ **Entschieden (18.11.2026):** Flows werden nur verdichtet gespeichert (Summen je Interface, größte Gesprächspartner je Minute) als normale Metriken. Keine Flow-Rohdaten, kein eigener Flow-Speicher | Kein `FlowSink` und kein weiterer Speicher nötig. Bewusste Abgrenzung zu Verkehrsanalyse-Werkzeugen wie ntopng |
| K12 | ✅ **Entschieden (18.11.2026):** Wie in Abschnitt 10 vorgeschlagen, in einem eigenen Plan nach der Migration. Ursprüngliche Frage: Welche Erfassungstechniken haben Vorrang? Vorschlag in Erweiterbarkeit (Abschnitt 10) | Reihenfolge der Umsetzung nach dem SNMP-Kern |
| K10 | ✅ **Entschieden (18.11.2026):** Eigene Bearer-Tokens je Mandant mit Rolle, gehasht gespeichert ([SEC-rest-tls-and-tenant-tokens](../../adr/SEC-rest-tls-and-tenant-tokens.md)). Ursprüngliche Frage: Auth der neuen REST-API: bestehende Token-Tabelle des Web-Moduls übernehmen oder eigenes Modell (z. B. mTLS-Rollen, OIDC)? | Bestimmt den REST-Adapter und die Berechtigungsprüfung im Kern |

---

## 3. Zielarchitektur

Der Kern besteht aus Domäne und Anwendungsfällen. Alles, was mit der Außenwelt spricht, ist ein
Adapter an einem Port. Treibende Adapter (links) rufen Anwendungsfälle auf; getriebene Adapter
(rechts) werden vom Kern über Ports benutzt.

```mermaid
flowchart LR
  subgraph IN[Treibende Adapter]
    A1[Compat-RPC\nUnix-Socket, Icinga Web 2]
    A2[REST + OpenAPI]
    A3[CLI]
    A4[Mesh-RPC\nandere Nodes]
    A5[Icinga-Perfdata-Spool]
    A6[Icinga-API-Stream]
    A7[Scheduler-Takt]
  end
  subgraph CORE[Kern]
    P1((Management-Port))
    P2((Ingest-Port))
    UC[Anwendungsfälle]
    D[Domäne\nSzenarien, Scheduler, Änderungserkennung,\nDiscovery, Rollen]
  end
  subgraph OUT[Getriebene Adapter]
    B1[SNMP\nasync-snmp]
    B2[Zustandsspeicher\nredb]
    B3[Metrik-Speicher\nrrdcached, rrdtool]
    B4[Inventar-Repository\nMySQL-Schema heute]
    B5[Peer-Link\nNetstring, JSON-RPC, mTLS]
    B6[PKI\nrcgen, rustls]
    B7[TCP-Probe]
    B8[Export\nClickHouse]
  end
  A1 & A2 & A3 --> P1
  A4 & A5 & A6 --> P2
  A7 --> UC
  P1 & P2 --> UC --> D
  UC --> B1 & B2 & B3 & B4 & B5 & B6 & B7 & B8
```

**Schichten und Abhängigkeitsrichtung**

| Schicht | Inhalt | Darf abhängen von |
| --- | --- | --- |
| Domäne | Modelle (Target, Credential, Scenario, Measurement, InventoryRecord, ChangeEvent, NodeIdentity, Role), reine Logik (Slot-Scheduler, Szenario-Auswertung inkl. DataMangler und Lookup-Maps, Checksummen-Diff, Discovery-Job-Zustand, Target-Health) | nichts außer `std`, `serde` |
| Anwendung | Anwendungsfälle und Port-Traits | Domäne |
| Adapter | Implementierungen der Ports, Übersetzung von und zu Protokollen | Anwendung, Domäne, Infrastruktur-Crates |
| Composition Root | `imedge-node`: verdrahtet Adapter je Rolle, liest Konfiguration | alles |

Die Domäne ist synchron und frei von I/O. Damit ist sie mit aufgezeichneten SNMP-Antworten
vollständig testbar, und das Verhalten von Scheduler und Szenario-Auswertung lässt sich Zeile für
Zeile gegen die PHP-Implementierung vergleichen.

---

## 4. Ports

### Treibende Ports (Nutzung von außen)

Der **Management-Port** ist die einzige fachliche Schnittstelle nach außen. Er kennt Geräte,
Szenarien, Discovery, Metriken, Inventar und Nodes, aber keine Icinga-Begriffe, keine
Redis-Stream-IDs und keine SQL-Tabellen.

| Port-Bereich | Anwendungsfälle |
| --- | --- |
| Node | Identität, Einstellungen, Features, Verbindungen, Listener, Routen, Neustart |
| SNMP ad hoc | get, getNext, getBulk, walk auf ein Target |
| Szenarien | Definitionen lesen, Szenario für ein Target ausführen oder auslösen, Objektdarstellung, Target-Health |
| Discovery | Scan starten (Bereiche, Generator, Credential), Jobs auflisten, Ergebnisse lesen und abonnieren, stoppen, löschen |
| Konfiguration | Credentials und Targets je Edge setzen und verteilen |
| Änderungsstrom | Änderungen ab Position lesen (vorwärts und rückwärts) |
| Metriken | Stores verwalten, Daten lesen, Graph rendern, erste/letzte Werte, Berechnungen, Dateien zur Löschung vormerken |
| Inventar | Geräte, Interfaces, Entities, Sensoren usw. abfragen (neu, heute nur per direktem DB-Zugriff) |

Der **Ingest-Port** nimmt Daten von außen an: Änderungsströme anderer Nodes, Messwerte aus Icinga
(Spool, API-Stream).

### Getriebene Ports

```rust
// Auszug, Signaturen vereinfacht
trait SnmpPort {
    async fn get(&self, t: &Target, oids: &[Oid]) -> Result<Vec<VarBind>>;
    async fn get_next(&self, t: &Target, oids: &[Oid]) -> Result<Vec<VarBind>>;
    async fn get_bulk(&self, t: &Target, oids: &[Oid], max_rep: u32) -> Result<Vec<VarBind>>;
    fn walk(&self, t: &Target, root: Oid) -> impl Stream<Item = Result<VarBind>>;
    async fn probe(&self, addrs: impl Stream<Item = SocketAddr>, c: &Credential) -> impl Stream<Item = ProbeResult>;
}
trait StateStore {            // ersetzt redis-tables
    fn apply(&self, table: &TableId, rows: RowSet) -> Result<Vec<ChangeEvent>>; // Diff + Changelog atomar
    fn changes_since(&self, pos: StreamPos, max: usize) -> Result<Vec<ChangeEvent>>;
    fn changes_before(&self, pos: StreamPos, max: usize) -> Result<Vec<ChangeEvent>>;
}
trait MetricSink   { async fn write(&self, batch: MeasurementBatch) -> Result<()>; }
trait MetricQuery  { async fn fetch(&self, q: RrdQuery) -> Result<Series>; async fn graph(&self, g: GraphSpec) -> Result<Image>; }
trait InventoryRepository { async fn apply(&self, node: NodeId, batch: Vec<ChangeEvent>) -> Result<StreamPos>; async fn query(&self, q: InventoryQuery) -> Result<Rows>; }
trait ConfigSource { async fn credentials_for(&self, node: NodeId) -> Result<Vec<Credential>>; async fn targets_for(&self, node: NodeId) -> Result<Vec<Target>>; }
trait PeerLink     { async fn call(&self, node: NodeId, req: Request) -> Result<Response>; }
trait CertificateAuthority { fn sign(&self, csr: Csr, roles: Roles) -> Result<Certificate>; }
trait Clock        { fn now(&self) -> Timestamp; }
```

`StreamPos` ist ein Domänentyp (monoton steigende Sequenz). Wie er nach außen aussieht, entscheidet
der jeweilige Adapter.

---

## 5. Adapter

### Treibende Adapter

| Adapter | Zweck | Bemerkung |
| --- | --- | --- |
| **Compat-RPC** | Heutiges JSON-RPC (Netstring) über `/run/imedge/node.sock`, inkl. Weiterleitung an entfernte Nodes (`withTarget`) | Bildet die vom Web-Modul genutzten Methoden (31 per Code-Suche gefunden) 1:1 ab, inkl. Redis-artiger Positionen (`<ms>-<n>`, `+`, `-`, `0-0`). Einziger Ort, an dem Icinga-Web-Wissen liegt |
| **REST + OpenAPI** | Neue, versionierte, abstrakte API (`/api/v1/...`) für beliebige Clients | Ersetzt mittelfristig die JSON-Endpunkte, die heute im Web-Modul liegen (REST-Methoden mit Bearer-Token, Grafana-Endpunkte für Geräte, Interfaces, Metriken) |
| CLI | Betrieb vor Ort | Spricht denselben Management-Port über den Unix-Socket |
| Mesh-RPC | Aufrufe anderer Nodes | Netstring + JSON-RPC über mTLS, protokollkompatibel zu PHP-Nodes |
| Icinga-Perfdata-Spool | Liest das Spool-Verzeichnis | Ingest-Port, nur Hub |
| Icinga-API-Stream | Check-Ergebnisse aus der Icinga-API | Ingest-Port, nur Hub |
| Scheduler-Takt | Löst fällige Szenarien aus | Taktquelle, Logik liegt im Domänen-Scheduler |

### Getriebene Adapter

| Port | Adapter | Bemerkung |
| --- | --- | --- |
| SnmpPort | async-snmp (RustCrypto-Backend, ohne MIB-Parser), geteilter UDP-Socket, Engine-Cache, Master-Key-Cache | AES-192/256 in beiden Schlüsselvarianten prüfen, ggf. eigene Erweiterung im Adapter |
| StateStore | redb (eingebettet) | Tabellen + Changelog in einer Transaktion |
| MetricSink, MetricQuery | eigener rrdcached-Client (Textprotokoll); rrdtool als externer Prozess für `graph` | RRD-Dateiformat unverändert |
| InventoryRepository, ConfigSource | sqlx MySQL, **heutiges Schema** inkl. Migrationen | Gebündelte Schreibvorgänge; weitere Datenbanken später als zusätzlicher Adapter |
| PeerLink | tokio-rustls, Netstring-Codec, JSON-RPC, Distance-Vector-Routing | Strikte mTLS-Prüfung mit Übergangsmodus |
| CertificateAuthority | x509-cert + p256 (RustCrypto), RSA-Bestand über ring, eigener CA-Speicher oder externe CA (step-ca, Vault) | Rollen als X.509-Erweiterung |
| Export | ClickHouse | optional |
| TCP-Probe | tokio TcpStream | |

---

## 6. Rollen als Zusammenstellung von Adaptern

Eine Rolle ist keine eigene Codebasis, sondern eine Verdrahtung im Composition Root. Damit bleibt
der heutige Einzel-Node-Betrieb möglich.

| Profil | Aktive Adapter | Entspricht heute |
| --- | --- | --- |
| `edge` | SNMP, TCP-Probe, **MetricSink/MetricQuery (lokaler Metric-Store)**, StateStore, PeerLink, Mesh-RPC, CLI, Scheduler | Node mit snmp-/tcp-/metrics-feature |
| `hub` | InventoryRepository, ConfigSource, MetricSink/Query für Icinga-Perfdata, Icinga-Ingest, Export, CA, Compat-RPC, REST, PeerLink | Node mit inventory-/metrics-feature |
| `all-in-one` | alle | Heutige Standardinstallation (alle Features auf einem Node) |

---

## 7. Funktionsabdeckung

Jede heutige Funktion hat einen Anwendungsfall und einen Adapter. Nichts entfällt, was das Web-Modul
oder ein anderer Node nutzt.

### SNMP

| Heute | Ziel | Status |
| --- | --- | --- |
| SNMP v1, v2c, v3 (USM) | SnmpPort / async-snmp | abgedeckt |
| Auth: MD5, SHA-1, SHA-224, SHA-256, SHA-384, SHA-512 | async-snmp (MD5, SHA-1/SHA-2) | abgedeckt |
| Privacy: DES, 3DES, AES-128, AES-192, AES-256 und die Cisco-Varianten AES-192C, AES-256C | async-snmp für DES/3DES/AES; Schlüsselerweiterung der Cisco-Varianten zu prüfen | **prüfen** |
| get, getNext, getBulk, walk ad hoc | Management-Port „SNMP ad hoc“ | abgedeckt |
| Discovery: Bereichsscan mit IP-Generator, Jobs, Ergebnisse, Abo, Stopp, Löschen | Domäne „Discovery-Job“, SnmpPort `probe` | abgedeckt |
| 25 Szenarien aus `scenarios.json` + 5 nur als PHP-Klasse (BGP4v2, Cisco-VRF, Cisco-Sensoren, alte Cisco-CPU, ipAddrTable) | Szenario-Definitionen als Daten, Auswertung in der Domäne | abgedeckt, 5 Szenarien ins JSON übernehmen |
| Slot-Scheduler, Target-Health | Domäne, 1:1 portiert | abgedeckt |
| Ereignisse Interface up/down, Boot | Domänenereignisse | abgedeckt |
| Szenario auslösen, Objektdarstellung | Management-Port „Szenarien“ | abgedeckt |
| Traps/Informs | heute nur PDU-Typen in der Bibliothek, kein Empfänger | nicht gefordert; mit async-snmp später als treibender Adapter möglich |

### Metriken

| Heute | Ziel | Status |
| --- | --- | --- |
| Metric-Stores anlegen, löschen, auflisten | Management-Port „Metriken“ | abgedeckt |
| RRD: graph, data, first, last, pending, calculate, info, tune, merge, flush, forget, delete | MetricQuery/MetricSink über rrdcached und rrdtool | abgedeckt |
| Dateien zur Löschung vormerken | Anwendungsfall „Metriken“ | abgedeckt |
| SNMP-Messwerte (Traffic, Pakete, Fehler …) | Domäne → MetricSink | abgedeckt |
| Icinga-Perfdata-Spool, Icinga-API-Stream | Ingest-Adapter | abgedeckt |
| InfluxDB-Export | Export-Adapter für ClickHouse | ersetzt |
| Selbstüberwachung | interne Messwerte → MetricSink | abgedeckt, ohne Redis-Zähler |

### Inventar

| Heute | Ziel | Status |
| --- | --- | --- |
| Szenario-Ergebnisse in Tabellen mit Checksummen | StateStore `apply` (Diff + Changelog) | abgedeckt |
| Änderungsstrom lesen (`streamDbChanges`, `getDbStream`) | Management-Port „Änderungsstrom“ | abgedeckt |
| Abgleich in zentrale DB mit Position und Fehlerstatus je Node | InventoryRepository | abgedeckt, gebündelt statt zeilenweise |
| Node-Registrierung, Schema-Migrationen, Single-Instance-Sperre | Hub-Anwendungsfälle, sqlx | abgedeckt |
| Credentials und Targets je Node verteilen | ConfigSource + PeerLink | abgedeckt |
| Inventar abfragen | heute nur direkter DB-Zugriff des Web-Moduls | **neu** über Management-Port |

---

## 8. Performance

Ziel: jede Kennzahl mindestens so gut wie die PHP-Basislinie. Die Basislinie wird vor dem Umbau
gemessen; ohne sie ist „identisch oder besser“ nicht prüfbar.

### Heiße Pfade

| Pfad | Heute | Ziel | Erwartung |
| --- | --- | --- | --- |
| SNMP kodieren/dekodieren | BER in PHP, ein Event-Loop je Worker-Prozess | BER in Rust, mehrere Kerne, geteilter UDP-Socket | besser |
| SNMPv3-Schlüssel | je Engine abgeleitet | Master-Key-Cache, Engine-Cache | besser |
| Ergebnis → lokaler Zustand | Lua-Skript in Redis je Zeile, über Unix-Socket, JSON-kodiert | Aufruf im Prozess, eine Transaktion je Szenario-Ergebnis | besser |
| Edge → Hub | `XREAD COUNT 10000`, JSON-RPC | gleiches Protokoll, optional mit LZ4 komprimiert (lz4_flex) | gleich oder besser |
| Hub → MySQL | eine SQL-Anweisung je Änderung | Mehrzeilen-Upserts je Tabelle in einer Transaktion, Reihenfolge je Schlüssel erhalten | deutlich besser |
| Messwert → RRD | Poller kodiert jeden Messwert als JSON → Lua-Skript in der eigenen Redis-Instanz des Metric-Stores → Redis-Stream → `MainUpdateHandler` liest per XREAD → rrdcached `BATCH` | Poller → Kanal im Prozess (kein JSON, kein Redis) → gebündelt → rrdcached `BATCH` | besser: zwei Prozessgrenzen und zwei Serialisierungen weniger |
| Ort der Speicherung | lokal beim abfragenden Node | unverändert lokal; RRD-Abfragen laufen über das Mesh dorthin | gleich: Schreiblast bleibt verteilt, kein WAN-Verkehr für Messwerte |
| RRD-Dateien schreiben | rrdcached | rrdcached | gleich; bleibt die Obergrenze je Node (Platten-I/O) |
| Graph rendern | rrdtool-Prozess | rrdtool-Prozess | gleich |
| Discovery | eigener Sende-/Empfangsprozess, IPC | Tasks im Prozess, Ratenbegrenzung konfigurierbar | besser; Standardrate wie heute, um Netze nicht stärker zu belasten |
| Speicher | PHP-Prozesse + mehrere Redis-Instanzen | ein Prozess | besser |

### Durchsatz: sehr viele Metriken in kurzer Zeit

IMEdge soll sehr viele Metriken in kurzer Zeit erfassen. Die Zielarchitektur erhält das, wenn drei
Regeln eingehalten werden:

1. **Messwerte bleiben lokal.** Der Metric-Store läuft auf dem Node, der abfragt (wie heute).
   Messwerte gehen nie zum Hub und nie über das WAN; nur Inventaränderungen werden zentral
   abgeglichen. Mehr Nodes bedeuten damit linear mehr Gesamtdurchsatz.
2. **Kein persistenter Zwischenspeicher im Messwert-Pfad.** redb ist nur für Inventar und
   Konfiguration da. Messwerte gehen über einen begrenzten Kanal im Speicher direkt gebündelt an
   rrdcached; dessen Journal sorgt für Haltbarkeit, wie heute.
3. **Der Abfragepfad nutzt alle Kerne.** Mehrere UDP-Sockets (z. B. einer je Kern), Abfragen
   gebündelt per getBulk, SNMPv3-Schlüssel und Engine-IDs im Cache. Die Rust-Krypto für SNMPv3
   (RustCrypto) nutzt AES-NI bzw. die ARMv8-Krypto-Erweiterungen zur Laufzeit; TLS (ring) liegt
   nicht im Messwert-Pfad.

Damit verschiebt sich die Grenze vom PHP-Prozess (ein Event-Loop je Worker, JSON und Redis je
Messwert) zu dem, was auch heute schon begrenzt: Antwortzeit der Geräte, Netz und Platten-I/O von
rrdcached. Die konkreten Zahlen hängen am Mengengerüst (K3) und werden mit den Abnahmekriterien
unten gemessen.

### Abnahmekriterien

| Kennzahl | Messung |
| --- | --- |
| Geschriebene Messwerte pro Sekunde je Node (Abfrage bis rrdcached `BATCH`) | gleiche Testumgebung, steigende Target-Zahl bis zur Sättigung |
| Abgefragte Targets pro Sekunde, bei gleicher Szenario-Mischung | SNMP-Simulator (z. B. snmpsim) mit aufgezeichneten Walks realer Geräte |
| p50/p99-Latenz einer Szenario-Ausführung | gleiche Testumgebung |
| End-to-End-Latenz: Abfrage bis Zeile in MySQL | Edge + Hub + MySQL im Testaufbau |
| Discovery: geprüfte Adressen pro Sekunde bei gleicher Rate | /16-Bereich gegen Simulator |
| CPU und RAM je 1.000 Targets | Prozessmessung über 24 h |
| Änderungen pro Sekunde in MySQL | Lastgenerator auf dem Ingest-Port |

Jede Kennzahl ist ein CI-Gate: Ein Build, der die PHP-Basislinie unterschreitet, wird nicht
ausgeliefert.

---

## 9. Crate-Auswahl

Regel nach Entscheidung K1: **reines Rust, wenn produktionsreif und ohne Funktionsverlust; sonst die
Lösung mit dem kleinsten C-Anteil; nie Systembibliotheken.** Daneben bewertet: Funktionsumfang für
A1–A3, Reife und Pflege, Lizenz (MIT/Apache-2.0), Passung zu tokio. Gewählt ist jeweils die beste
Option, die A7 erfüllt; wo das nur mit Abstrichen geht, steht es in der Spalte Risiko.

### Stufen für „nativ“

| Stufe | Bedeutung | Beispiel | Zulässig |
| --- | --- | --- | --- |
| 0 | Reines Rust, nur `rustc` nötig | redb, sqlx-mysql, RustCrypto | **bevorzugt** |
| 1 | C/C++/Assembler im Crate, beim Build übersetzt, statisch gelinkt, keine Systembibliothek zur Laufzeit | ring, aws-lc-rs, zstd (vendored), rusqlite mit `bundled` | nur wo Stufe 0 nicht produktionsreif ist |
| 2 | Gegen eine Systembibliothek gelinkt | openssl, native-tls, net-snmp (snmptools), librrd (rrd-Crate), libsqlite3 ohne `bundled`, aws-lc-sys gegen ein installiertes AWS-LC | nein |
| extern | Separates Programm, per Prozess aufgerufen, nicht gelinkt | rrdcached, rrdtool | nur auf dem Hub, wie heute |

### Bewertung je Bereich

| Bereich | Gewählt | Stufe | Verworfene Alternativen | Begründung | Risiko |
| --- | --- | --- | --- | --- | --- |
| SNMP | [async-snmp](https://docs.rs/async-snmp) 0.18.x, Feature `crypto-rustcrypto`, ohne `mib`, ohne `crypto-fips` | 0 | [snmp2](https://docs.rs/snmp2) (MIB-Unterstützung über snmptools → net-snmp, Stufe 2; Krypto wahlweise OpenSSL), csnmp (nur v2c), rusnmp (0.1), Eigenbau auf rasn-snmp | Einziges Crate mit v1/v2c/v3, getBulk und Walk, geteiltem UDP-Socket, Engine- und Schlüssel-Cache und Notifications; Standard-Krypto ist reines RustCrypto | Vor 1.0, ein Hauptentwickler, schnelle Versionsfolge (0.18.0 baute auf docs.rs nicht); Version pinnen, hinter `SnmpPort` kapseln; AES-192C/256C prüfen |
| MIB | **keiner im Node** | – | mib-rs | Der PHP-Node nutzt keinen MIB-Parser; Szenarien enthalten numerische OIDs. MIB-Auflösung nur, falls die REST-API Namen anbieten soll, dann mib-rs auf dem Hub | – |
| TLS | rustls 0.23 mit Provider **ring** | 1 | rustls-graviola (reines Rust, x86_64/aarch64, laut Autor noch „sehr neu“), rustls-rustcrypto (laut Projekt nicht für Produktion), aws-lc-rs (vollständige C-Bibliothek, nur bei FIPS-Pflicht K2) | Kein reiner Rust-Provider ist produktionsreif. ring hat von den etablierten Providern den kleinsten C-Anteil (Rust und Assembler aus BoringSSL, wenig C) und ist Standard in sqlx und rcgen | Wechsel auf rustls-graviola, sobald stabil; Provider deshalb an einer Stelle im Workspace wählbar halten und Graviola im Testbetrieb mitlaufen lassen |
| PKI | **Ziel:** x509-cert (Builder) + p256/ecdsa (RustCrypto), x509-parser; **Übergang:** RSA-Signaturen der bestehenden CA über ring | 0 (Ziel) / 1 (Übergang) | rcgen (braucht ring oder aws-lc-rs für Krypto), rsa-Crate (reines Rust, aber anfällig für die Marvin-Timing-Attacke RUSTSEC-2023-0071, kein Fix) | Neue Schlüssel und eine neue CA als ECDSA P-256 sind vollständig in Rust machbar. Die bestehende RSA-CA (A11) signiert per RPC über das Netz; RSA dort nur mit ring, nicht mit dem rsa-Crate | Migration der CA auf ECDSA (neue CA, alte bleibt im Trust-Store, bis alle Zertifikate erneuert sind); danach entfällt RSA |
| Runtime | tokio | 0 | smol | Ökosystem (sqlx, axum, async-snmp) setzt tokio voraus | – |
| Lokaler Speicher | [redb](https://docs.rs/redb) 4.x | 0 | fjall (LSM, gut bei Schreiblast, jünger), sled (stagniert), rusqlite mit `bundled` (Stufe 1, nach K1 zulässig, aber SQL-Schicht unnötig) | Stabil gepflegt, ACID, MVCC, stabiles Dateiformat | Ein Schreiber je Datenbank: Schreibvorgänge bündeln |
| MySQL | [sqlx](https://docs.rs/sqlx) 0.9, `mysql` + `tls-rustls-ring-webpki` | 0/1 | mysql_async (ebenfalls Rust, kleinere Verbreitung), diesel (sync, mysqlclient: Stufe 2) | Treiber in reinem Rust, Pool, Transaktionen, Migrationen | MSRV 1.94 (K9); RSA-Auth ohne TLS braucht Feature `mysql-rsa` |
| RRD | **eigener rrdcached-Client** (Textprotokoll, wenige hundert Zeilen) + rrdtool als Prozess | 0 + extern | rrdcached-client (klein, kaum verbreitet; Proxmox hat ihn kopiert und angepasst), rrd-Crate (librrd, Stufe 2), RRD-Format und Graph-Rendering in Rust neu schreiben | Protokoll ist einfach, volle Kontrolle über Batching. Ein Rust-Ersatz für rrdtool ist nicht ohne Funktionsverlust möglich: web-grapher schickt rrdtool-`graph`-Befehle | rrdtool und rrdcached bleiben externe C-Programme auf dem Hub (wie heute, nicht gelinkt) |
| HTTP-Client (Icinga-API, ClickHouse) | reqwest 0.13 mit `default-features = false`, `rustls-no-provider`, Provider aus dem Workspace (ring) | 0 + TLS-Provider | Standard-reqwest (zieht aws-lc-rs), native-tls (OpenSSL: Stufe 2) | Verbreitet, Streaming für den Icinga-Event-Stream | Standard-Features ziehen aws-lc-rs an: im Workspace abschalten |
| REST-Server | axum + utoipa / utoipa-axum | 0 | aide, poem-openapi, actix-web | axum ist tokio-nativ; utoipa ist das verbreitetste OpenAPI-Werkzeug und aktiv gepflegt | – |
| Mesh-RPC | eigene Schicht: serde_json + tokio-util (Netstring-Codec) | 0 | jsonrpsee (HTTP/WebSocket, kein Netstring-Framing, Rückrufe vom Server schwierig) | Wire-Kompatibilität mit PHP-Nodes, beidseitige Aufrufe | Eigener Code, durch Vertragstests abgesichert |
| Kompression | lz4_flex | 0 | zstd (C, Stufe 1), ruzstd (reines Rust, Encoder noch eingeschränkt) | Reines Rust, schnell; Kompressionsrate reicht für JSON-Änderungsströme | zstd nur, falls Messungen eine deutlich bessere Rate für langsame WAN-Strecken zeigen |
| Krypto für gespeicherte Geheimnisse (A9) | RustCrypto: aes-gcm bzw. chacha20poly1305, argon2, sha2 | 0 | aws-lc-rs (nur bei FIPS-Pflicht K2) | Reines Rust, gleiche Familie wie in async-snmp | – |
| Konfiguration, CLI | serde + toml, clap | 0 | figment, config-rs | Einfach, ausreichend | – |
| Logging, Metriken | tracing, tracing-subscriber, tracing-journald; prometheus-client | 0 | log, metrics-exporter-prometheus | Strukturiertes Logging, journald ohne libsystemd | – |
| systemd | sd-notify | 0 | libsystemd-Bindings (Stufe 2) | Reines Socket-Protokoll | – |
| Sonstiges | uuid, jiff, ipnet, sntpc, sysinfo/procfs | 0 | chrono | – | – |
| Tests | snmpsim (Python, nur Testumgebung), testcontainers für MySQL | – | – | Simuliert Geräte aus aufgezeichneten Walks | Nicht Teil des Produkts |

### Durchsetzung

- `cargo deny` mit Sperrliste: `openssl`, `openssl-sys`, `native-tls`, `snmptools`, `rrd`,
  `aws-lc-sys` (Ausnahme nur bei FIPS-Pflicht K2), `zstd-sys`, `libsqlite3-sys`.
- **C-Anteil als CI-Gate:** `cargo tree -i cc` listet alle Crates, die C übersetzen. Erlaubt ist nur
  `ring`; jedes weitere Crate bricht den Build und braucht eine dokumentierte Begründung.
- **Wo C bleibt:** ring (TLS, RSA-Übergang der CA) im Binary; rrdtool und rrdcached als externe
  Programme auf dem Hub. Alles andere ist reines Rust.
- CI baut statisch für `x86_64-unknown-linux-musl` und `aarch64-unknown-linux-musl` und prüft mit
  `ldd`, dass keine dynamischen Bibliotheken gelinkt sind.
- TLS-Provider an genau einer Stelle im Workspace festlegen (heute ring, später rustls-graviola);
  rustls, reqwest und sqlx so konfigurieren, dass keines native-tls oder einen zweiten Provider
  nachzieht.

---

## 10. Erweiterbarkeit über SNMP hinaus

IMEdge lässt sich auf weitere Erfassungstechniken ausweiten, ohne Speicherung, Abgleich, Mesh oder
API zu ändern. Voraussetzung ist ein protokollneutrales Szenario-Modell; für fast alle relevanten
Techniken gibt es Rust-Crates ohne C-Code.

### Protokollneutrales Szenario-Modell

Heute ist ein Szenario SNMP-spezifisch (OIDs, `get`/`walk`). Künftig besteht es aus drei Teilen, und
nur der erste kennt das Protokoll:

| Teil | Inhalt | Beispiel SNMP | Beispiel gNMI |
| --- | --- | --- | --- |
| Quelle | Protokoll, Abfrage oder Abo, Intervall | `walk` auf `ifXTable`, alle 15 s | Subscribe `SAMPLE` auf `/interfaces/interface/state/counters`, alle 10 s |
| Abbildung | Welche Rohwerte welche Felder ergeben, inkl. Umrechnungen (heute DataMangler) | `ifHCInOctets` → `in_octets` | `in-octets` → `in_octets` |
| Ziel | Metrik, Inventar-Tabelle oder Ereignis | Metrik `interface_traffic`, Tabelle `snmp_interface_status` | dieselbe Metrik und Tabelle |

Damit landen Interface-Zähler aus SNMP und gNMI in denselben Metriken; Oberflächen und Abfragen
merken keinen Unterschied. Die vorhandenen 25 Szenarien aus `scenarios.json` werden 1:1 in dieses
Format übersetzt; DB-Tabellen und RRD-Dateien ändern sich nicht.

**Zwei Arten von Erfassungs-Adaptern**

```rust
// Abfragend: vom Scheduler ausgelöst (SNMP, ICMP, HTTP, Redfish, NETCONF, Prometheus)
trait PollCollector {
    fn protocol(&self) -> Protocol;
    async fn collect(&self, target: &Target, source: &SourceSpec) -> Result<RawSample>;
}
// Empfangend: läuft dauerhaft und liefert, was Geräte schicken (Traps, Syslog, gNMI, Flows, OTLP)
trait PushReceiver {
    fn protocol(&self) -> Protocol;
    async fn run(self, sink: IngestSink) -> Result<()>;
}
```

Die Abbildung von `RawSample` auf Metriken, Inventar und Ereignisse liegt in der Domäne und ist für
alle Protokolle gleich. Neuer Port dafür: `EventSink` (Ereignisse aus Traps, Syslog). Flows laufen
über einen Verdichter in der Domäne in den normalen `MetricSink`.

**Flows brauchen einen eigenen Speicher.** NetFlow, IPFIX und sFlow liefern Einzeldatensätze in sehr
großer Zahl; RRD ist dafür ungeeignet. Der Edge verdichtet sie (z. B. Top-N-Gesprächspartner und
Summen je Interface und Minute) und schreibt nur die Verdichtung als Metriken. Rohdaten werden nicht
gespeichert (Entscheidung K11); für detaillierte Verkehrsanalyse bleibt ein spezialisiertes Werkzeug
wie ntopng zuständig.

### Priorisierte Erweiterungen

| Stufe | Technik | Warum | Aufwand |
| --- | --- | --- | --- |
| 1 | ICMP (Ping) | Basis jedes Monitorings, testet den `PollCollector` | gering |
| 1 | SNMP-Traps und -Informs | Fehlen heute (K8), async-snmp kann es | gering |
| 1 | Syslog | Ereignisse, testet den `PushReceiver` | gering |
| 1 | HTTP(S), TLS-Zertifikatsablauf, DNS | Ausbau des tcp-feature | gering |
| 2 | gNMI Streaming-Telemetrie | Größter Hebel für das Mengenziel: Geräte senden selbst im Sekundentakt, keine Abfrage-Runden | mittel |
| 3 | Redfish | Server-Hardware (Sensoren, Netzteile, Inventar) | mittel |
| 3 | Prometheus scrapen, OTLP empfangen | Erschließt Anwendungs- und Exporter-Metriken | mittel |
| 3 | NETCONF | Strukturiertes Inventar moderner Netzgeräte | mittel |
| 4 | NetFlow/IPFIX, sFlow (nur verdichtet) | Ergänzt SNMP-Zähler um „wer mit wem“; Verdichtung am Edge, keine Rohdaten (K11) | mittel |
| 4 | OPC UA, Modbus, MQTT | Nur bei Industrie- oder IoT-Kunden; aktiv und nur lesend, Abgrenzung zu Zeek siehe unten | mittel |
| – | WinRM/WMI, SSH-CLI auslesen | Keine empfehlenswerte Rust-Basis geprüft, fehleranfällig | zurückgestellt |

### Crate-Bewertung je Technik

Gleiche Regel wie in Abschnitt 9: reines Rust bevorzugt, keine Systembibliotheken.

| Technik | Gewählt | Stufe | Verworfen / Alternative | Risiko und Hinweise |
| --- | --- | --- | --- | --- |
| SNMP-Traps, Informs | async-snmp, Modul `notification` | 0 | – | Empfang mit Akzeptanzregeln; v1/v2c-Community schwächer als v3 |
| ICMP | [surge-ping](https://docs.rs/surge-ping) 0.9 | 0 | – | Ein Socket für viele Ziele; unter Linux ohne Root über DGRAM-Sockets (`net.ipv4.ping_group_range`), sonst `CAP_NET_RAW` |
| Syslog | [syslog_loose](https://docs.rs/syslog_loose) 0.23 | 0 | syslog_rfc5424, syslog_rfc3164 (je nur ein Format) | Tolerant gegenüber RFC 5424 und 3164, auch von Vector genutzt; Port 514 braucht `CAP_NET_BIND_SERVICE` |
| HTTP(S), TLS-Ablauf | reqwest (schon gewählt), x509-parser | 0 + TLS-Provider | – | – |
| DNS | hickory-resolver | 0 | – | Version nicht im Detail geprüft |
| gNMI | **eigener Client:** tonic + prost, Code aus `gnmi.proto`, kompiliert mit [protox](https://docs.rs/protox) | 0 + TLS-Provider | [ginmi](https://docs.rs/ginmi) (314 Zeilen, letzte Version Februar 2024) | protox ersetzt den C++-Compiler `protoc` beim Build; Subscribe-Modi SAMPLE und ON_CHANGE gegen reale Geräte testen |
| NETCONF | [rustnetconf](https://docs.rs/rustnetconf) 0.12 | 0 + TLS-Provider | netconf-rust | Baut auf russh und rustls, ohne OpenSSL und libssh2. Über russh hängt das rsa-Crate (Marvin-Advisory) an: für Client-Schlüssel Ed25519 statt RSA |
| Redfish | [nv-redfish](https://docs.rs/nv-redfish) (NVIDIA, Apache-2.0) | 0 | rufish (klein), redfish 0.3, eigener Client über reqwest | Typen aus den Redfish-Schemata generiert, OEM-Erweiterungen wählbar; für reine Abfrage reicht ein Teil |
| NetFlow v5/v9, IPFIX | [netflow_parser](https://docs.rs/netflow_parser) 1.x | 0 | – | Template-Cache je Exporter, mit Größenbegrenzung |
| sFlow v5 | [sflow-parser](https://docs.rs/sflow-parser) 0.7 oder flowparser-sflow 0.3 | 0 | – | Beide jung; sflow-parser ist abhängigkeitsfrei und prüft gegen die Spezifikation |
| Prometheus scrapen | reqwest + eigener Parser für das Textformat | 0 | – | Format ist einfach; Crate-Auswahl nicht geprüft |
| OTLP empfangen | tonic + prost mit den OpenTelemetry-Proto-Definitionen (protox) | 0 + TLS-Provider | – | Nur Metriken, keine Traces |
| OPC UA | [async-opcua](https://docs.rs/async-opcua) 0.18 (Client) | 0 | open62541-Bindings (C-Bibliothek) | Krypto über RustCrypto. **Lizenz MPL-2.0** (Copyleft auf Dateiebene) prüfen |
| Modbus, MQTT | tokio-modbus, rumqttc | 0 | – | Nicht im Detail geprüft |
| Flow-Speicher | entfällt (K11: nur Verdichtung in RRD-Metriken) | – | ClickHouse, Parquet | – |

### OT-Bereich: Abgrenzung zu Zeek

IMEdge würde im OT-Bereich **aktiv** Prozess- und Zustandswerte abfragen (OPC UA, Modbus, MQTT).
Zeek beobachtet den Verkehr **passiv** an einem Spiegelport und dient der Sicherheitsüberwachung.
Beide ergänzen sich; eine Konkurrenz entsteht nur, wenn IMEdge Verkehr mitliest und auswertet – das
ist nicht vorgesehen.

Regeln für OT-Adapter, weil aktive Abfragen in Steuerungsnetzen ein Risiko sind:

- **Nur lesend:** Die Adapter bieten keine Schreiboperationen an (kein Modbus-Write, kein
  OPC-UA-Write oder Methodenaufruf).
- **Last begrenzt:** Abfrageraten je Steuerung fest begrenzt und konfigurierbar; lieber
  OPC-UA-Subscriptions als schnelles Polling.
- **Freigabe durch den Anlagenbetreiber:** OT-Ziele werden ausdrücklich als solche markiert und erst
  nach Freigabe abgefragt.

### Auswirkungen auf Leistung und Betrieb

- **Push-Quellen umgehen den Scheduler.** gNMI und Flows liefern kontinuierlich; Flows werden am
  Edge im Speicher verdichtet und pro Minute als Metriken geschrieben; jeder `PushReceiver` braucht
  einen begrenzten Puffer und eine definierte Reaktion bei Überlast (verwerfen und zählen statt
  blockieren).
- **Messwerte aus Push-Quellen gehen denselben kurzen Weg** zum lokalen Metric-Store wie
  SNMP-Messwerte; die Durchsatzregeln aus Abschnitt 8 gelten unverändert.
- **Rechte:** Empfänger auf Ports unter 1024 (Traps 162, Syslog 514) und ICMP brauchen Capabilities,
  die die systemd-Unit gezielt vergibt (`AmbientCapabilities`), statt den Dienst als root laufen zu
  lassen.

---

## 11. Bruchanalyse heute vs. Ziel

Bewertung: ✅ kein Bruch · 🟡 kein Bruch dank Kompatibilitätsadapter · 🔴 bewusster Bruch

| Schnittstelle | Heute | Ziel | Bewertung | Abfederung |
| --- | --- | --- | --- | --- |
| Web-Modul → Node: 31 RPC-Methoden über `/run/imedge/node.sock` (`node.*`, `snmp.*`, `rrd.*`, `metrics.*`, `metricStore.*`, `inventory.*`) | JSON-RPC, Netstring | Compat-RPC-Adapter auf dem Management-Port | 🟡 | Vertragstests mit aufgezeichneten Anfragen und Antworten des PHP-Nodes |
| Weiterleitung an entfernte Nodes (`withTarget`) | Mesh-Routing | PeerLink + Mesh-RPC | ✅ | |
| Positionen in Änderungs- und Discovery-Strömen (`streamDbChanges`, `getDbStream` mit `+`, `streamDiscoveryJobResults` ab `0-0`) | Redis-Stream-IDs | `StreamPos`, im Compat-Adapter als `<ms>-<n>` ausgegeben | 🟡 | Beim Wechsel eines Nodes von PHP auf Rust: neue Positionen größer als die zuletzt gespeicherte oder Vollabgleich über Checksummen |
| Zentrale DB: 39 Tabellen, Migrationen, direkt gelesen und beschrieben vom Web-Modul (u. a. `snmp_credential`, `snmp_agent`, `snmp_discovery_rule`, `rrd_file`, `datanode`) | inventory-feature besitzt das Schema | InventoryRepository-Adapter mit identischem Schema | 🟡 | Im SQLite-Modus privat; im MySQL-Modus bleibt das Schema unverändert und mit dem Web-Modul geteilt |
| Tabellennamen im Änderungsstrom | Edge bestimmt Zieltabelle und Spalten direkt (`dbTable`, `dbColumn` im Szenario) | Domäne liefert typisierte Datensätze, das Repository bildet auf Tabellen ab | 🟡 | Abbildung im Adapter erzeugt dieselben Tabellen und Spalten |
| Node ↔ Node | Netstring + JSON-RPC über mTLS | gleich, strikte Prüfung | 🟡 | Übergangsmodus: alte Zertifikate als `peer` ohne Admin-Rechte |
| RRD-Dateien, rrdcached | je Store eigene Redis-, rrdcached- und rrdtool-Prozesse | rrdcached + rrdtool, Store-Metadaten in redb | ✅ | Dateiformat unverändert |
| Icinga-Anbindung (Spool, API-Stream) | metrics-feature | Ingest-Adapter auf dem Hub | ✅ | |
| JSON-Endpunkte für Dritte (REST-Methoden mit Token, Grafana) | im Web-Modul | REST-Adapter auf dem Hub | ✅ | Web-Endpunkte bleiben, bis Clients umgestellt sind |
| Feature-Aktivierung per RPC (`node.enableFeature`) | lädt `feature.php` von beliebigem Pfad | entfällt, Features per Konfiguration | 🔴 | Vom Web-Modul nicht aufgerufen; nur `node.getFeatures` bleibt |
| Worker- und Log-API (`worker.*`, Log-Weiterleitung) | intern | entfällt | ✅ | nur intern genutzt |
| Konfiguration | JSON je Feature, Symlinks | eine TOML-Datei | 🔴 | Import-Werkzeug liest die alte Konfiguration |
| Paket, Dienst, Socket-Pfad | RPM, `imedge.service`, `/run/imedge/node.sock` | gleich | ✅ | Pfade und Dienstname bleiben |

**Fazit:** Für Icinga Web 2 und bestehende Datenbanken ändert sich nichts, solange Compat-RPC,
MySQL-Schema-Adapter und Positionsformat beibehalten werden. Die beiden bewussten Brüche betreffen
nur Betrieb und Sicherheit, nicht die Nutzung.

Der schrittweise Weg dorthin steht im [Migrationsplan](#12-migrationsplan).

---

## 12. Migrationsplan

Die Migration läuft in zwölf Schritten (0–11), jeder mit eigenem Abnahmekriterium. Nach jedem
Schritt ist das System lauffähig, und PHP- und Rust-Nodes können gemischt betrieben werden: Ein
Rückweg auf PHP bleibt bis zum Abschluss von Schritt 10 möglich.

**Zwei Stufen (Entscheidung vom 19.11.2026, K6):** Stufe 1 umfasst alles, was ein Edge-Node am
unveränderten PHP-Hub braucht, bis zu seinem Schattenbetrieb und der Umstellung Node für Node.
Datenbank, Hub und Icinga Web 2 bleiben dabei unverändert. Stufe 2 bringt den Hub (Schritt 8), REST
für Grafana und Skripte, Traps und die Umstellung des Hubs, sobald alle Edge-Nodes Rust sind; der
Hub läuft dann auf SQLite oder, für Icinga Web 2, auf der MySQL-DB des PHP-Hubs. Die Schritte unten
gelten weiter, ihre Reihenfolge folgt diesen Stufen; den Schnitt in Tickets enthält
`docs/plan/rust-migration/`.

```mermaid
flowchart LR
  S0[0 Entscheidungen] --> S1[1 Basislinie und Verträge]
  S1 --> S2[2 Workspace und Kern]
  S2 --> S3[3 Mesh und PKI]
  S3 --> S4[4 Compat-RPC und CLI]
  S4 --> S5[5 Pilot TCP und ICMP]
  S5 --> S6[6 SNMP-Kern]
  S6 --> S7[7 Metric-Store]
  S6 --> S8[8 Hub]
  S7 --> S9[9 Schattenbetrieb]
  S8 --> S9
  S9 --> S10[10 Rollout]
  S10 --> S11[11 Nach der Migration]
```

### Übersicht

| Schritt | Ziel | Abnahme (Kurzform) | Rückweg |
| --- | --- | --- | --- |
| 0 | Offene Entscheidungen treffen | K2–K10, K12 entschieden; Lizenz (K7) geklärt | – |
| 1 | Heutiges Verhalten messbar und prüfbar machen | PHP-Basislinie gemessen; Verträge aufgezeichnet | – |
| 2 | Leeres, aber vollständiges Gerüst | CI mit allen Gates grün | – |
| 3 | Rust-Node spricht mit PHP-Nodes | Verbindung, Routing und RPC in beide Richtungen | Rust-Node abschalten |
| 4 | Icinga Web 2 sieht den Rust-Node | Node-Ansichten im Web-Modul funktionieren unverändert | Rust-Node abschalten |
| 5 | Adapter-Struktur an einfachen Fällen beweisen | TCP- und ICMP-Ergebnisse identisch zu Referenz | Rust-Node abschalten |
| 6 | SNMP vollständig | Alle Szenarien liefern dieselben Inventarzeilen wie PHP | PHP-Node übernimmt Targets wieder |
| 7 | Messwerte lokal speichern | RRD-Dateien gleichwertig, Durchsatz ≥ PHP | PHP-Metric-Store weiter nutzen |
| 8 | Zentrale Aufgaben im Rust-Hub | DB-Inhalte identisch zum PHP-Hub; REST v1 verfügbar | PHP-inventory-feature wieder aktivieren |
| 9 | Nachweis im Parallelbetrieb | Abweichungen null oder erklärt; Leistung ≥ Basislinie | Pilotstandort bleibt auf PHP |
| 10 | Alle Nodes umstellen | Kein PHP-Node mehr im Betrieb; Übergangsmodi aus | ab hier nur noch Rust |
| 11 | Abstrakte Nutzung und Erweiterungen | Neue Clients nutzen REST; erste neue Techniken produktiv | – |

### Schritt 0: Entscheidungen treffen

- **Ziel:** Alles klären, was Architektur oder Rechtslage bestimmt, bevor Code entsteht.
- **Inhalt:** Lizenz der Kern-Repos und Verhältnis zum Upstream (K7), Mengengerüst (K3), FIPS (K2),
  Hochverfügbarkeit des Hubs (K4), Datenbanken (K5), Dauer des Mischbetriebs (K6), Traps (K8),
  Toolchain (K9), REST-Authentifizierung (K10), Reihenfolge der Erweiterungen (K12).
- **Ergebnis:** Entscheidungen im Abschnitt Klärungsbedarf (Abschnitt 2) eingetragen.
- **Abnahme:** K7 und K3 sind entschieden; ohne K7 beginnt keine Übernahme von `scenarios.json` oder
  DB-Schema.

### Schritt 1: Basislinie und Verträge

- **Ziel:** Das heutige Verhalten so festhalten, dass jeder spätere Schritt dagegen geprüft werden
  kann.
- **Inhalt:**
  - Testumgebung mit SNMP-Simulator (snmpsim) und aufgezeichneten Walks realer Geräte aus jedem
    Szenario.
  - PHP-Basislinie für alle Abnahmekriterien aus [Performance](#8-performance) messen, bis zur
    Sättigung.
  - Anfragen und Antworten der Compat-Methoden an einem laufenden PHP-Node aufzeichnen (heute 31 per
    Code-Suche gefunden; Liste vervollständigen).
  - Wire-Protokoll zwischen Nodes spezifizieren: Netstring-Framing, JSON-RPC-Methoden,
    Routing-Nachrichten, Positionsformat der Ströme.
  - DB-Schema einfrieren (Stand inventory-feature v0.20.0 inkl. Mandanten) und fehlende
    Szenario-Tabellen klären.
- **Ergebnis:** Benchmark-Aufbau, Messbericht der Basislinie, Vertragstests (rot gegen leeren
  Rust-Node), Protokollspezifikation.
- **Abnahme:** Vertragstests laufen gegen den PHP-Node grün; Basislinie ist dokumentiert.

### Schritt 2: Workspace und Kern

- **Ziel:** Das Gerüst der hexagonalen Architektur mit allen Qualitätsregeln.
- **Inhalt:**
  - Cargo-Workspace mit Domäne, Anwendung, Ports, Adaptern und Composition Root; Profile `edge`,
    `hub`, `all-in-one`.
  - CI-Gates: `cargo deny` mit Sperrliste, Prüfung, dass nur `ring` C übersetzt, statische
    musl-Builds mit `ldd`-Prüfung, Abhängigkeitsregel „Domäne ohne Infrastruktur“.
  - Konfiguration als TOML und Import-Werkzeug für die heutige JSON-Konfiguration.
  - systemd-Unit, RPM-Paket mit gleichem Dienstnamen und Socket-Pfad.
- **Ergebnis:** Installierbares Paket, das startet, sich identifiziert und sauber beendet.
- **Abnahme:** Alle CI-Gates grün; Import-Werkzeug übersetzt die Konfiguration eines bestehenden
  PHP-Nodes ohne Verlust.

### Schritt 3: Mesh und PKI

- **Ziel:** Ein Rust-Node wird vollwertiges Mitglied eines bestehenden PHP-Netzes.
- **Inhalt:**
  - PeerLink: Netstring + JSON-RPC über rustls (ring), Distance-Vector-Routing.
  - Strikte mTLS-Prüfung mit Rollen; Übergangsmodus, der PHP-Zertifikate nur als `peer` ohne
    Admin-Rechte annimmt.
  - PKI: neue Schlüssel als ECDSA P-256 (reines Rust); Signaturen der bestehenden RSA-CA über ring;
    Enrollment-Token für neue Nodes.
- **Ergebnis:** Rust-Node verbindet sich mit PHP-Nodes, wird geroutet und beantwortet Node-RPCs.
- **Abnahme:** Verbindung und RPC-Aufrufe in beide Richtungen; Routen über mindestens zwei Hops; ein
  PHP-Zertifikat ohne Rolle erhält keinen Admin-Zugriff.

### Schritt 4: Compat-RPC und CLI

- **Ziel:** Icinga Web 2 bedient den Rust-Node, ohne dass sich am Web-Modul etwas ändert.
- **Inhalt:** Unix-Socket `/run/imedge/node.sock`, alle `node.*`-Methoden des Compat-Vertrags,
  Weiterleitung an entfernte Nodes, CLI über denselben Socket.
- **Ergebnis:** Rust-Node erscheint im Web-Modul mit Name, Verbindungen, Listenern, Features.
- **Abnahme:** Vertragstests für `node.*` grün; manuelle Prüfung der Node-Ansichten im Web-Modul.

### Schritt 5: Pilot TCP und ICMP

- **Ziel:** Das protokollneutrale Szenario-Modell und den `PollCollector` an einfachen Fällen
  beweisen.
- **Inhalt:** TCP-Checks (heutiges tcp-feature), ICMP als erste neue Technik, Scheduler, Messwert-
  und Ereignispfad bis in die Domäne.
- **Ergebnis:** Erste fachliche Daten aus Rust-Nodes.
- **Abnahme:** TCP-Ergebnisse identisch zum PHP-Node; ICMP-Werte plausibel gegen Referenzmessung.

### Schritt 6: SNMP-Kern

- **Ziel:** SNMP mit allen heutigen Varianten, Szenarien und Discovery.
- **Inhalt:**
  - SnmpPort über async-snmp: v1, v2c, v3 mit allen Auth- und Privacy-Verfahren; AES-192C/256C
    prüfen und bei Bedarf im Adapter ergänzen.
  - Szenarien aus `scenarios.json` in das neue Format übersetzen, die fünf reinen PHP-Szenarien
    ergänzen, DataMangler und Lookup-Maps in der Domäne.
  - Slot-Scheduler und Target-Health 1:1 portieren.
  - StateStore (redb) mit Changelog; Compat-Positionsformat für `streamDbChanges` und `getDbStream`.
  - Discovery mit Jobs, Ergebnissen und Abo; `snmp.*`-Methoden des Compat-Vertrags.
- **Ergebnis:** Rust-Node fragt Geräte ab und liefert Inventaränderungen in den Strom.
- **Abnahme:** Für alle aufgezeichneten Walks entstehen exakt dieselben Inventarzeilen wie beim
  PHP-Node; Vertragstests für `snmp.*` grün.

### Schritt 7: Metric-Store

- **Ziel:** Messwerte lokal speichern, schneller als heute.
- **Inhalt:** Eigener rrdcached-Client mit `BATCH`, Messwert-Pfad ohne JSON und Redis, `rrd.*`-,
  `metrics.*`- und `metricStore.*`-Methoden (Graphen über rrdtool), Selbstüberwachung.
- **Ergebnis:** Rust-Node schreibt RRD-Dateien, die das Web-Modul und web-grapher wie gewohnt
  anzeigen.
- **Abnahme:** RRD-Dateien inhaltlich gleichwertig zu PHP; geschriebene Messwerte pro Sekunde
  mindestens auf PHP-Basislinie.

### Schritt 8: Hub

- **Ziel:** Zentrale Aufgaben im Rust-Hub.
- **Inhalt:**
  - InventoryRepository: heutiges MySQL-Schema inkl. Mandanten, gebündelte Upserts, Positionen und
    Fehlerstatus je Node.
  - ConfigSource: Credentials und Targets je Node verteilen; Zugangsdaten verschlüsselt übertragen
    und speichern (A9).
  - Icinga-Ingest (Spool, API-Stream) in einen eigenen Metric-Store; Export optional.
  - REST-API v1 mit OpenAPI für Inventar, Metriken, Discovery und Nodes;
    `inventory.*`-Compat-Methoden.
- **Ergebnis:** Rust-Hub ersetzt einen PHP-Node mit inventory- und metrics-feature.
- **Abnahme:** DB-Inhalte nach gleicher Eingabe identisch zum PHP-Hub; Änderungen pro Sekunde in
  MySQL mindestens auf Basislinie; REST v1 dokumentiert.

### Schritt 9: Schattenbetrieb

- **Ziel:** Nachweis unter echten Bedingungen.
- **Inhalt:** An einem Pilotstandort fragen PHP- und Rust-Node dieselben Geräte ab, in getrennte
  Datenbanken und Metric-Stores; täglicher automatischer Vergleich von Inventar und Messwerten;
  Lastmessung über mindestens zwei Wochen.
- **Ergebnis:** Vergleichsbericht.
- **Abnahme:** Keine unerklärten Abweichungen; alle Leistungskennzahlen mindestens auf
  PHP-Basislinie.

### Schritt 10: Rollout

- **Ziel:** Alle Nodes auf Rust umstellen.
- **Inhalt:**
  - Node für Node: Rust installieren, Konfiguration importieren, Targets übernehmen. Damit kein
    Abgleich verloren geht, startet der neue Änderungsstrom mit Positionen oberhalb der letzten
    gespeicherten, oder es läuft ein Vollabgleich über Checksummen.
  - RRD-Dateien bleiben liegen und werden weiterverwendet.
  - Zertifikate mit Node-UUID und Rollen neu ausstellen; danach Übergangsmodus abschalten.
  - CA auf ECDSA umstellen; alte RSA-CA bleibt im Trust-Store, bis alle Zertifikate erneuert sind.
- **Ergebnis:** Reiner Rust-Betrieb.
- **Abnahme:** Kein PHP-Node mehr aktiv; keine Zertifikate ohne Rolle mehr; Redis-Instanzen
  entfernt.
- **Rückweg bis zur Abnahme:** PHP-Paket bleibt installierbar; Redis-Daten des umgestellten Nodes
  werden bis zur Abnahme aufbewahrt.

### Schritt 11: Nach der Migration

- **Abstrakte Nutzung:**
  1. Neue Clients (Automatisierung, Grafana, eigene Oberflächen) nutzen nur REST.
  2. Das Web-Modul bleibt bei direktem DB-Zugriff und Compat-RPC; ein Wechsel auf REST ist nicht
     geplant (Entscheidung vom 19.11.2026). Installationen mit Icinga Web 2 betreiben den Hub im
     MySQL-Modus.
- **Erweiterungen** in der Reihenfolge aus Erweiterbarkeit (Abschnitt 10): SNMP-Traps, Syslog,
  HTTP/TLS/DNS, dann gNMI, Redfish, Prometheus/OTLP, NETCONF, verdichtete Flows, OT-Protokolle.
- **Beobachten:** rustls-graviola; Umstellung, sobald produktionsreif.

---

## 13. Offene Punkte

| Punkt | Warum wichtig | Nächster Schritt |
| --- | --- | --- |
| AES-192C/AES-256C (Cisco-Schlüsselerweiterung) in async-snmp | A1: alle SNMP-Varianten | Gegen ein Gerät oder snmpsim testen; sonst Erweiterung im Adapter |
| Szenario-Tabellen fehlen im veröffentlichten Schema (z. B. `device_software_installed`, `bgp_peer`, `network_cdp_cache`, `device_storage`) | Schreibfehler stoppen heute den Abgleich eines Nodes | Klären, ob diese Szenarien aktiv sind oder das Schema unvollständig ist |
| PHP-Basislinie fehlt | A4 ist sonst nicht prüfbar | Benchmark-Aufbau mit snmpsim, Messung der PHP-Version |
| Vollständige Liste und exaktes Antwortformat der Compat-Methoden (Code-Suche kann dynamisch zusammengesetzte Aufrufe übersehen) | A6 ohne Bruch | Anfragen und Antworten eines laufenden PHP-Nodes aufzeichnen |
| CA von RSA auf ECDSA P-256 umstellen | Erst danach ist die PKI vollständig in Rust; bis dahin RSA-Signaturen über ring | Neue CA erzeugen, alte im Trust-Store belassen, Zertifikate bei der nächsten Erneuerung neu ausstellen |
| rustls-graviola beobachten | Einziger Weg, TLS ohne C umzusetzen | Im Testbetrieb mitlaufen lassen; umstellen, sobald der Autor es für den Produktiveinsatz freigibt |
| Entscheidungen K2–K10, K12 | Mehrere Adapter und die Crate-Auswahl hängen davon ab | Siehe Klärungsbedarf (Abschnitt 2) |
| Doppelte Schlüssel werden heute ignoriert (`Duplicate entry`) | Gebündelte Upserts ändern dieses Verhalten | Semantik als Upsert festlegen und dokumentieren |

---

## 14. Referenzstand der analysierten Repos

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

*Bewertungen beruhen auf einer Code-Durchsicht; nichts davon ist gebaut oder gemessen. Zugehörige
Analyse: `imedge-node-rust.md`.*
