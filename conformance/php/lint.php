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

$stream = fopen('php://temp', 'w+b');
$output = new StreamOutput($stream, StreamOutput::VERBOSITY_NORMAL, false);

try {
    $exitCode = $application->run($input, $output);
} catch (Throwable $e) {
    // A wrong option or a missing file: the message goes to stderr and the command fails.
    fwrite(STDERR, 'In '.$e::class.' line '.$e->getLine().':'.\PHP_EOL.'  '.$e->getMessage().\PHP_EOL);
    $exitCode = 255;
}

rewind($stream);
$stdout = stream_get_contents($stream);

if (255 === $exitCode) {
    echo $stdout, json_encode(['exception' => $e::class, 'message' => $e->getMessage()], \JSON_UNESCAPED_SLASHES | \JSON_UNESCAPED_UNICODE | \JSON_THROW_ON_ERROR), \PHP_EOL;
    exit($exitCode);
}

// A directory's files come out in the order the filesystem lists them, which is not the same on every
// machine. The fixtures keep one directory's JSON report sorted by file name, the order the port reports.
$filenames = $options['filename'] ?? null;

if ('json' === ($options['--format'] ?? null) && \is_array($filenames) && 1 === \count($filenames) && is_dir(reset($filenames))) {
    $entries = json_decode($stdout, true, 512, \JSON_THROW_ON_ERROR);
    usort($entries, static fn (array $a, array $b): int => strcmp($a['file'], $b['file']));
    $stdout = json_encode($entries, \JSON_PRETTY_PRINT | \JSON_UNESCAPED_SLASHES | \JSON_UNESCAPED_UNICODE | \JSON_THROW_ON_ERROR).\PHP_EOL;
}

echo $stdout;

exit($exitCode);
