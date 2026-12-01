<?php
// Stops the ReactPHP event loop when a request ends. react/async 4 of icinga-php-thirdparty runs
// the loop to its end at shutdown, and the IMEdge module's RPC client never closes its
// connection to the node, so every request that asked the node would hang (bench/icingaweb2.sh).
register_shutdown_function(static function (): void {
    if (class_exists('React\EventLoop\Loop', false)) {
        \React\EventLoop\Loop::stop();
    }
});
