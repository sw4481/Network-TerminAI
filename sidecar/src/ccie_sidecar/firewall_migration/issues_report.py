"""Owned, bounded display copy of validated v3 diagnostics; never an assessor."""
import json
from pathlib import Path

_CATALOG = json.loads(Path(__file__).with_name('issues_catalog.json').read_text('utf-8'))
_MAX_GROUPS = 512
# Conservative reservation per finding, including three examples and JSON escaping.
_ROW_BYTES = 4096
_FALLBACK = dict(title='Review needed', category='review',
    whatFound='A source diagnostic needs review; no specific explanation is available for this code.',
    whyMatters='Its migration impact cannot be described reliably from this report alone.',
    nextStep='Inspect the recorded source diagnostic before deciding how to proceed.')


def project(assessment, binding):
    """Project only already-validated assessment issues, never source values or IDs."""
    groups = {}
    for issue in assessment['issues']:
        key = issue['component'] + ':' + issue['code']
        if key not in groups:
            if len(groups) >= _MAX_GROUPS:
                raise ValueError('Too many issue groups')
            groups[key] = dict(count=0, sources=set(), locations=set(), examples=[], blocking=False)
        group = groups[key]
        group['count'] += 1  # occurrence distinguishes rows; it is not a location count.
        group['sources'].add(issue['source_id'])
        group['blocking'] |= issue['blocking']
        location = (issue['span']['line_start'], issue['span']['line_end'])
        if len(group['examples']) < 3 and location not in group['locations']:
            group['locations'].add(location)
            group['examples'].append(dict(label='Source location', startLine=location[0], endLine=location[1]))

    active = {c['name']: bool(c['blocked_features']) for c in assessment['components']}
    findings = []
    for key, group in sorted(groups.items()):
        owned = _CATALOG.get(key, _FALLBACK)
        component, code = key.split(':', 1)
        blocks_migration = group['blocking'] and active[component]
        out_of_scope = group['blocking'] and not active[component]
        category = 'review' if out_of_scope and owned['category'] == 'migration_blocker' else owned['category']
        what_found = ('Recorded outside the selected migration scope. ' if out_of_scope else '') + owned['whatFound']
        next_step = ('Informational unless this component enters the migration scope. ' if out_of_scope else '') + owned['nextStep']
        findings.append(dict(key=key, component=component, code=code,
            title=owned['title'], category=category, whatFound=what_found,
            whyMatters=owned['whyMatters'], nextStep=next_step,
            diagnosticCount=group['count'], affectedCount=len(group['sources']),
            blocksMigration=bool(blocks_migration), aiAvailable=key in _CATALOG,
            examples=group['examples']))
    return dict(binding=dict(binding), totalDiagnosticCount=len(assessment['issues']),
                totalAffectedLocations=len({source for group in groups.values() for source in group['sources']}),
                findings=findings), len(groups) * _ROW_BYTES + 1024
