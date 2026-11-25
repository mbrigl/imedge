<?php
/**
 * Takes the golden file of the RRD definitions from the PHP node (ticket 31-rrd-files-in-the-change-stream).
 *
 *     php bench/rrd_definitions_golden.php <dir of the PHP clones> [rrdtool] \
 *         > crates/imedge-adapter-php-hub/tests/golden/rrd-definitions.json
 *
 * For a few measurements it runs the PHP node's own path from a measurement to the rows of its
 * archive set and data source list: `DsHelper` picks the data sources, rrdtool creates the file
 * with them and `SampleRraSet::full()`, as `RrdFileStore` does, `RrdInfo` parses what rrdtool's
 * info prints, and `DeferredRedisTables` takes the UUIDv5 of the set's and the list's text. It
 * prints, for each measurement, the data sources and archives as `RrdInfo` holds them, the texts,
 * the UUIDs, and the definition of each archive.
 *
 * LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the classes of the metrics
 * feature this script calls, and the namespace of its UUIDs; it copies no code of them.
 */

$php = $argv[1] ?? exit("usage: php bench/rrd_definitions_golden.php <dir of the PHP clones> [rrdtool]\n");
$rrdtool = $argv[2] ?? 'rrdtool';
require "$php/node/vendor/autoload.php";
require "$php/metrics-feature/vendor/autoload.php";

use IMEdge\Metrics\Ci;
use IMEdge\Metrics\Measurement;
use IMEdge\Metrics\Metric;
use IMEdge\Metrics\MetricDatatype;
use IMEdge\MetricsFeature\FileInventory\SampleRraSet;
use IMEdge\MetricsFeature\Rrd\DsHelper;
use IMEdge\RrdStructure\RrdInfo;
use Psr\Log\NullLogger;
use Ramsey\Uuid\Uuid;

// DeferredRedisTables::NS_RRD_DEFINITION
const NS_RRD_DEFINITION = '2e012390-58f9-4e84-8d15-ac61fec61ff1';

$measurements = [
    'counters' => [['ifInOctets', MetricDatatype::COUNTER], ['ifOutOctets', MetricDatatype::COUNTER]],
    'gauge' => [['sensorValue', MetricDatatype::GAUGE]],
    'names' => [
        ['in-octets/s', MetricDatatype::DERIVE],
        ['ifHCInUcastPktsTooLong', MetricDatatype::COUNTER],
        ['ifHCInUcastPktsTooLongToo', MetricDatatype::COUNTER],
    ],
];

$dir = sys_get_temp_dir() . '/imedge-rrd-definitions-' . getmypid();
@mkdir($dir);
$namespace = Uuid::fromString(NS_RRD_DEFINITION);
$golden = [];
foreach ($measurements as $name => $metrics) {
    $measurement = new Measurement(
        new Ci('192.0.2.1', 'golden', $name),
        1795290000,
        array_map(fn ($m) => new Metric($m[0], 1, $m[1]), $metrics)
    );
    $dsList = DsHelper::getDataSourcesForMeasurement(new NullLogger(), $measurement);
    $file = "$dir/$name.rrd";
    $command = sprintf(
        '%s create %s -s 1 -b 1795290000 %s %s',
        escapeshellarg($rrdtool),
        escapeshellarg($file),
        $dsList,
        SampleRraSet::full()
    );
    exec($command, $out, $status);
    if ($status !== 0) {
        exit("rrdtool create failed: $command\n");
    }
    $lines = [];
    exec(sprintf('%s info %s', escapeshellarg($rrdtool), escapeshellarg($file)), $lines, $status);
    if ($status !== 0) {
        exit("rrdtool info failed\n");
    }
    unlink($file);
    $info = RrdInfo::parseLines($lines);
    // RedisTableStore::wantCi applies the aliases of the data sources DsHelper picked.
    $info->getDsList()->applyAliasMapFromDsList($dsList);
    $dataSources = [];
    foreach ($info->getDsList()->getDataSources() as $ds) {
        $dataSources[] = [
            'name' => $ds->getName(),
            'alias' => $ds->getAlias(),
            'type' => $ds->getType(),
            'heartbeat' => $ds->getHeartbeat(),
            'min' => $ds->getMin(),
            'max' => $ds->getMax(),
        ];
    }
    $archives = [];
    foreach ($info->getRraSet()->getRras() as $rra) {
        $archives[] = [
            'function' => $rra->getConsolidationFunction(),
            'xff' => $rra->getXFilesFactor(),
            'steps' => $rra->getSteps(),
            'rows' => $rra->getRows(),
            'definition' => (string) $rra,
        ];
    }
    $golden[$name] = [
        'data_sources' => $dataSources,
        'archives' => $archives,
        'data_source_list' => (string) $info->getDsList(),
        'data_source_list_uuid' => Uuid::uuid5($namespace, $info->getDsList())->toString(),
        'archive_set' => (string) $info->getRraSet(),
        'archive_set_uuid' => Uuid::uuid5($namespace, $info->getRraSet())->toString(),
        'step' => $info->getStep(),
        'rrd_version' => $info->getRrdVersion(),
    ];
}
@rmdir($dir);
echo json_encode($golden, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION), "\n";
