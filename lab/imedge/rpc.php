<?php
// Calls one JSON-RPC 2.0 method on a PHP node's control socket, framed as netstrings, and prints
// the result: a string as it is, anything else as JSON. The node's own `imedge rpc` passes no
// parameters, which metrics.createStore and ca.sign need.
//
// Usage: php rpc.php SOCKET METHOD [PARAMS_AS_JSON_ARRAY]

if ($argc < 3) {
    fwrite(STDERR, "usage: php rpc.php SOCKET METHOD [PARAMS_AS_JSON_ARRAY]\n");
    exit(2);
}
[, $socket, $method] = $argv;
$params = isset($argv[3]) ? json_decode($argv[3], true, 512, JSON_THROW_ON_ERROR) : null;

$conn = @stream_socket_client("unix://$socket", $errno, $error, 10);
if ($conn === false) {
    fwrite(STDERR, "rpc.php: $socket: $error\n");
    exit(1);
}
stream_set_timeout($conn, 120);
$request = ['jsonrpc' => '2.0', 'id' => 1, 'method' => $method];
if ($params !== null) {
    $request['params'] = $params;
}
$payload = json_encode($request, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES);
fwrite($conn, strlen($payload) . ':' . $payload . ',');

$buffer = '';
while (true) {
    $colon = strpos($buffer, ':');
    if ($colon !== false) {
        $length = (int) substr($buffer, 0, $colon);
        if (strlen($buffer) > $colon + 1 + $length) {
            $answer = json_decode(substr($buffer, $colon + 1, $length), true);
            $buffer = substr($buffer, $colon + 2 + $length);
            if (($answer['id'] ?? null) !== 1) {
                continue; // a notification of the node, not the answer
            }
            if (isset($answer['error'])) {
                fwrite(STDERR, "rpc.php: $method: " . json_encode($answer['error']) . "\n");
                exit(1);
            }
            $result = $answer['result'] ?? null;
            echo is_string($result) ? $result : json_encode($result, JSON_UNESCAPED_SLASHES), "\n";
            exit(0);
        }
    }
    $chunk = fread($conn, 65536);
    if ($chunk === false || $chunk === '') {
        $meta = stream_get_meta_data($conn);
        fwrite(STDERR, "rpc.php: $method: " . ($meta['timed_out'] ? 'timed out' : 'connection closed') . "\n");
        exit(1);
    }
    $buffer .= $chunk;
}
