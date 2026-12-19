<?php

declare(strict_types=1);

// Runs symfony/yaml's lint:yaml command the way a shell does, for the conformance fixtures: file names are
// relative to the working directory given as the first argument, standard input is whatever the generator
// pipes, and the exit code is kept. Usage: php lint.php <directory> '<input JSON>'.

require __DIR__ . '/vendor/autoload.php';

use Symfony\Component\Console\Application;
use Symfony\Component\Console\Input\ArrayInput;
use Symfony\Component\Console\Output\StreamOutput;
use Symfony\Component\Yaml\Command\LintCommand;

[, $directory, $inputJson] = $argv + [null, null, '[]'];
chdir($directory);

$options = json_decode($inputJson, true, 512, JSON_THROW_ON_ERROR);
$input = new ArrayInput(['command' => 'lint:yaml'] + $options);

$application = new Application();
$application->setAutoExit(false);
$application->setCatchExceptions(false);
$application->addCommand(new LintCommand());

$output = new StreamOutput(fopen('php://stdout', 'wb'), StreamOutput::VERBOSITY_NORMAL, false);

try {
    $exitCode = $application->run($input, $output);
} catch (Throwable $e) {
    // A wrong option or a missing file: the message goes to stderr and the command fails.
    fwrite(STDERR, 'In '.$e::class.' line '.$e->getLine().':'.\PHP_EOL.'  '.$e->getMessage().\PHP_EOL);
    echo json_encode(['exception' => $e::class, 'message' => $e->getMessage()], \JSON_UNESCAPED_SLASHES | \JSON_UNESCAPED_UNICODE | \JSON_THROW_ON_ERROR), \PHP_EOL;
    $exitCode = 255;
}

exit($exitCode);
