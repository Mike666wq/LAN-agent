#!/usr/bin/env python3
import argparse
import json
from pathlib import Path

import yaml


def first_match(rules, domain):
    domain = domain.lower().rstrip('.')
    for rule in rules:
        kind, value, *args = rule.split(',')
        value_lower = value.lower()
        if kind == 'MATCH':
            return value
        if ((kind == 'DOMAIN' and domain == value_lower) or
                (kind == 'DOMAIN-SUFFIX' and (domain == value_lower or domain.endswith('.' + value_lower))) or
                (kind == 'DOMAIN-KEYWORD' and value_lower in domain)):
            return args[0]
    return None


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--config', type=Path, default=Path('/etc/mihomo/config.yaml'))
    parser.add_argument('--cases', type=Path, default=Path(__file__).with_name('rule-tests.json'))
    parser.add_argument('--quiet', action='store_true')
    args = parser.parse_args()
    try:
        rules = yaml.safe_load(args.config.read_bytes())['rules']
        cases = json.loads(args.cases.read_bytes())['cases']
        failures = [i for i, case in enumerate(cases, 1)
                    if first_match(rules, case['domain']) != case['expect']]
    except Exception:
        raise SystemExit('Invalid rule test input') from None
    if not args.quiet:
        print('Cases:', len(cases), 'Failed indices:', failures)
    raise SystemExit(int(not cases or bool(failures)))
