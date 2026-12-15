<?php

declare(strict_types=1);

require __DIR__ . '/vendor/autoload.php';

use Composer\InstalledVersions;
use Symfony\Component\Yaml\Dumper;
use Symfony\Component\Yaml\Exception\DumpException;
use Symfony\Component\Yaml\Exception\ParseException;
use Symfony\Component\Yaml\Parser;
use Symfony\Component\Yaml\Schema\FileHeaderSchemaResolver;
use Symfony\Component\Yaml\Tag\TaggedValue;
use Symfony\Component\Yaml\Yaml;

date_default_timezone_set('UTC');

const CONFORMANCE_TEST_STRING = 'hello-const';
const CONFORMANCE_TEST_INT = 42;

$casesDir = dirname(__DIR__) . '/cases';
$fixturesDir = dirname(__DIR__) . '/fixtures';

if (!is_dir($fixturesDir)) {
    mkdir($fixturesDir, 0777, true);
}

$flagMap = [
    'DUMP_OBJECT' => Yaml::DUMP_OBJECT,
    'PARSE_EXCEPTION_ON_INVALID_TYPE' => Yaml::PARSE_EXCEPTION_ON_INVALID_TYPE,
    'PARSE_OBJECT' => Yaml::PARSE_OBJECT,
    'PARSE_OBJECT_FOR_MAP' => Yaml::PARSE_OBJECT_FOR_MAP,
    'DUMP_EXCEPTION_ON_INVALID_TYPE' => Yaml::DUMP_EXCEPTION_ON_INVALID_TYPE,
    'PARSE_DATETIME' => Yaml::PARSE_DATETIME,
    'DUMP_OBJECT_AS_MAP' => Yaml::DUMP_OBJECT_AS_MAP,
    'DUMP_MULTI_LINE_LITERAL_BLOCK' => Yaml::DUMP_MULTI_LINE_LITERAL_BLOCK,
    'PARSE_CONSTANT' => Yaml::PARSE_CONSTANT,
    'PARSE_CUSTOM_TAGS' => Yaml::PARSE_CUSTOM_TAGS,
    'DUMP_EMPTY_ARRAY_AS_SEQUENCE' => Yaml::DUMP_EMPTY_ARRAY_AS_SEQUENCE,
    'DUMP_NULL_AS_TILDE' => Yaml::DUMP_NULL_AS_TILDE,
    'DUMP_NUMERIC_KEY_AS_STRING' => Yaml::DUMP_NUMERIC_KEY_AS_STRING,
    'DUMP_NULL_AS_EMPTY' => Yaml::DUMP_NULL_AS_EMPTY,
    'DUMP_COMPACT_NESTED_MAPPING' => Yaml::DUMP_COMPACT_NESTED_MAPPING,
    'DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES' => Yaml::DUMP_FORCE_DOUBLE_QUOTES_ON_VALUES,
    'PARSE_EXCEPTION_ON_ALIAS' => Yaml::PARSE_EXCEPTION_ON_ALIAS,
];

function resolveFlags(array $names, array $flagMap): int
{
    $flags = 0;
    foreach ($names as $name) {
        if (!isset($flagMap[$name])) {
            throw new RuntimeException("Unknown flag: {$name}");
        }
        $flags |= $flagMap[$name];
    }
    return $flags;
}

function encodeValue(mixed $value): array
{
    if ($value === null) {
        return ['t' => 'null'];
    }
    if (is_bool($value)) {
        return ['t' => 'bool', 'v' => $value];
    }
    if (is_int($value)) {
        return ['t' => 'int', 'v' => $value];
    }
    if (is_float($value)) {
        if (is_nan($value)) {
            return ['t' => 'float', 'special' => 'nan'];
        }
        if (is_infinite($value)) {
            return ['t' => 'float', 'special' => $value > 0 ? 'inf' : '-inf'];
        }
        return ['t' => 'float', 'v' => $value];
    }
    if (is_string($value)) {
        if (preg_match('//u', $value) === 1) {
            return ['t' => 'str', 'v' => $value];
        }
        return ['t' => 'bytes', 'b64' => base64_encode($value)];
    }
    if ($value instanceof DateTimeInterface) {
        $micros = (int) $value->format('u');
        return [
            't' => 'datetime',
            'iso' => $value->format(match (true) {
                ($len = strlen(rtrim($value->format('u'), '0'))) === 0 => 'c',
                $len < 4 => 'Y-m-d\TH:i:s.vP',
                default => 'Y-m-d\TH:i:s.uP',
            }),
            'epoch' => $value->getTimestamp(),
            'micros' => $micros,
            'offset' => $value->getOffset(),
        ];
    }
    if ($value instanceof TaggedValue) {
        return [
            't' => 'tagged',
            'tag' => $value->getTag(),
            'v' => encodeValue($value->getValue()),
        ];
    }
    if ($value instanceof stdClass) {
        $entries = [];
        foreach (get_object_vars($value) as $k => $v) {
            $entries[] = ['k' => $k, 'v' => encodeValue($v)];
        }
        return ['t' => 'map', 'object' => true, 'v' => $entries];
    }
    if (is_array($value)) {
        if ($value === [] || array_is_list($value)) {
            $items = [];
            foreach ($value as $item) {
                $items[] = encodeValue($item);
            }
            return ['t' => 'seq', 'v' => $items];
        }
        $entries = [];
        foreach ($value as $k => $v) {
            $entries[] = ['k' => $k, 'v' => encodeValue($v)];
        }
        return ['t' => 'map', 'object' => false, 'v' => $entries];
    }
    if (is_object($value)) {
        return [
            't' => 'php_object',
            'class' => $value::class,
            'serialized' => serialize($value),
        ];
    }

    throw new RuntimeException('Unsupported value type: ' . get_debug_type($value));
}

function decodeInputValue(array $node): mixed
{
    return match ($node['t']) {
        'null' => null,
        'bool' => (bool) $node['v'],
        'int' => (int) $node['v'],
        'float' => isset($node['special'])
            ? match ($node['special']) {
                'inf' => INF,
                '-inf' => -INF,
                'nan' => NAN,
                default => throw new RuntimeException("Unknown special float: {$node['special']}"),
            }
            : (float) $node['v'],
        'str' => (string) $node['v'],
        'bytes' => base64_decode((string) $node['b64'], true),
        'datetime' => new DateTimeImmutable((string) $node['iso'], new DateTimeZone('UTC')),
        'seq' => array_map(decodeInputValue(...), $node['v']),
        'map' => (function () use ($node): array|stdClass {
            $arr = [];
            foreach ($node['v'] as $entry) {
                $arr[$entry['k']] = decodeInputValue($entry['v']);
            }
            return ($node['object'] ?? false) ? (object) $arr : $arr;
        })(),
        'tagged' => new TaggedValue((string) $node['tag'], decodeInputValue($node['v'])),
        default => throw new RuntimeException("Unknown input node type: {$node['t']}"),
    };
}

function encodeError(Throwable $e): array
{
    $shortClass = (new ReflectionClass($e))->getShortName();
    $err = [
        'type' => $shortClass,
        'message' => $e->getMessage(),
    ];
    if ($e instanceof ParseException) {
        $err['line'] = $e->getParsedLine();
        $err['snippet'] = $e->getSnippet();
    }
    return ['ok' => false, 'error' => $err];
}

$packages = [
    'symfony/yaml' => InstalledVersions::getPrettyVersion('symfony/yaml'),
    'symfony/polyfill-ctype' => InstalledVersions::getPrettyVersion('symfony/polyfill-ctype'),
];
ksort($packages);

$caseFiles = glob($casesDir . '/*.json');
sort($caseFiles);

$totalCases = 0;

foreach ($caseFiles as $caseFile) {
    $group = basename($caseFile, '.json');
    $spec = json_decode(file_get_contents($caseFile), true, 512, JSON_THROW_ON_ERROR);
    $results = [];

    foreach ($spec['cases'] as $case) {
        $op = $case['op'];
        $entry = ['id' => $case['id'], 'op' => $op];

        if ($op === 'parse') {
            $input = isset($case['input_b64'])
                ? base64_decode((string) $case['input_b64'], true)
                : (string) $case['input'];
            $flags = resolveFlags($case['flags'] ?? [], $flagMap);
            $maxNesting = (int) ($case['max_nesting'] ?? Parser::DEFAULT_MAX_NESTING_LEVEL);
            $maxAliases = (int) ($case['max_aliases'] ?? Parser::DEFAULT_MAX_ALIASES_FOR_COLLECTIONS);

            try {
                $val = Yaml::parse($input, $flags, $maxNesting, $maxAliases);
                $entry['out'] = ['ok' => true, 'value' => encodeValue($val)];
            } catch (Throwable $e) {
                $entry['out'] = encodeError($e);
            }
        } elseif ($op === 'dump') {
            $input = decodeInputValue($case['input']);
            $inline = (int) ($case['inline'] ?? 2);
            $indent = (int) ($case['indent'] ?? 4);
            $flags = resolveFlags($case['flags'] ?? [], $flagMap);
            $useDumper = (bool) ($case['use_dumper'] ?? false);

            try {
                if ($useDumper) {
                    $dumper = new Dumper($indent);
                    $yaml = $dumper->dump($input, $inline, (int) ($case['initial_indent'] ?? 0), $flags);
                } else {
                    $yaml = Yaml::dump($input, $inline, $indent, $flags);
                }
                $entry['out'] = ['ok' => true, 'yaml' => $yaml];
            } catch (Throwable $e) {
                $entry['out'] = encodeError($e);
            }
        } elseif ($op === 'resolve_schema_header') {
            $resolver = new FileHeaderSchemaResolver();
            $content = (string) $case['input'];
            $file = $case['file'] ?? null;
            try {
                $resolved = $resolver->resolve($content, $file);
                $entry['out'] = ['ok' => true, 'schema' => $resolved];
            } catch (Throwable $e) {
                $entry['out'] = encodeError($e);
            }
        } else {
            throw new RuntimeException("Unknown op: {$op}");
        }

        $results[] = $entry;
        ++$totalCases;
    }

    $fixture = [
        'format_version' => 1,
        'generated_by' => [
            'generator' => 'conformance/php/generate.php',
            'php' => PHP_VERSION,
            'packages' => $packages,
        ],
        'group' => $group,
        'cases' => $results,
    ];

    $json = json_encode($fixture, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION | JSON_THROW_ON_ERROR);
    file_put_contents($fixturesDir . '/' . $group . '.json', $json . "\n");
}

fwrite(STDOUT, "Generated {$totalCases} fixture cases across " . count($caseFiles) . " groups.\n");
