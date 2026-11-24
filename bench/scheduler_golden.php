<?php
/**
 * Takes the golden file of the scheduler from the PHP node (ticket 11-state-store-and-stream).
 *
 *     php bench/scheduler_golden.php <dir of the PHP clones> > crates/imedge-domain/tests/golden/scheduler.slots.json
 *
 * It loads the PHP node's scenario definitions and runs its scheduler's own classes on targets
 * whose UUIDs it derives from their number: for each scenario the scheduler runs, the slot of
 * each target (`SnmpTargetSlots`), and the slot that runs at given times of the wall clock
 * (`SlotTracker`, with the offset `SnmpScenarioScheduler::addScenario` gives it).
 *
 * LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the classes of the PHP scheduler
 * this script calls; it copies no code of them.
 */

$php = $argv[1] ?? exit("usage: php bench/scheduler_golden.php <dir of the PHP clones>\n");
require "$php/node/vendor/autoload.php";
require "$php/snmp-feature/vendor/autoload.php";

use Amp\Socket\InternetAddress;
use IMEdge\SnmpFeature\Polling\ScenarioDefinition\ConsistencyHelper;
use IMEdge\SnmpFeature\Polling\ScenarioDefinition\ScenarioDefinitionLoader;
use IMEdge\SnmpFeature\Polling\Worker\Scheduler\SlotTracker;
use IMEdge\SnmpFeature\Polling\Worker\Scheduler\SnmpTargetSlots;
use IMEdge\SnmpFeature\SnmpScenario\SnmpTarget;
use IMEdge\SnmpFeature\SnmpScenario\SnmpTargets;
use Ramsey\Uuid\Uuid;

// The scenarios SnmpScenarioScheduler::addScenario takes; it drops the others.
const SCHEDULED = [
    'interfaceTraffic', 'interfaceError', 'interfacePacket', 'interfaceStatus', 'sysInfo',
    'entity', 'entityIfMap', 'interfaceConfig', 'sensors',
];
// SnmpScenarioScheduler::initializeSlotTicker runs once, before any target is known.
const SLOTS = 20;
const TARGETS = 1500;
const TARGET_NAMESPACE = 'c0ffee00-1111-4222-8333-444455556666';

$credential = Uuid::fromString(TARGET_NAMESPACE);
$targets = new SnmpTargets();
$uuids = [];
for ($i = 0; $i < TARGETS; $i++) {
    $uuid = Uuid::uuid5(TARGET_NAMESPACE, "target-$i")->toString();
    $uuids[] = $uuid;
    $targets->add(new SnmpTarget($uuid, InternetAddress::fromString('192.0.2.1:161'), $credential));
}

$boot = 1_700_000_000_000;
$times = [0, 1, 250, 499, 500, 3_333, 9_999, 10_000, 14_999, 59_999, 61_234, 599_999, 899_999];
$scenarios = [];
foreach (ScenarioDefinitionLoader::fromJsonFile("$php/snmp-feature/data/scenarios.json") as $scenario) {
    if (! in_array($scenario->name, SCHEDULED, true)) {
        continue;
    }
    $slots = [];
    foreach (SnmpTargetSlots::calculate($targets, $scenario, SLOTS) as $slot => $list) {
        $slots[(string) $slot] = explode(',', $list);
    }
    ksort($slots, SORT_NUMERIC);
    $offset = ConsistencyHelper::uuidToNumber($scenario->uuid) % min(110, $scenario->interval - 2);
    $tracker = new SlotTracker(SLOTS, $scenario->interval, $boot, $offset);
    $at = [];
    foreach ($times as $ms) {
        $at[] = [$boot + $ms, $tracker->getSlotForHrTime($ms * 1_000_000)];
    }
    $scenarios[$scenario->uuid->toString()] = [
        'name' => $scenario->name,
        'interval' => $scenario->interval,
        'slots' => (object) $slots,
        'at' => $at,
    ];
}
ksort($scenarios);
echo json_encode([
    'php' => 'snmp-feature@e264775',
    'targets' => $uuids,
    'scenarios' => $scenarios,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES), "\n";
