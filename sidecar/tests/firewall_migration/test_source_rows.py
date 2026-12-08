"""Synthetic source-only table projection through the production worker seam."""
import hashlib
import json

import pytest
from ccie_sidecar.firewall_migration import assessment_v3, review_worker
from ccie_sidecar.firewall_migration.assessment import _canonical


def test_source_rows_worker_seam_exposes_source_declarations_without_assessment_blob():
    source = (b'config global\nconfig firewall policy\nedit 7\nset name "lab rule"\n'
              b'set action accept\nset srcaddr "lab host"\nnext\nend\nend\n')
    digest = hashlib.sha256(source).hexdigest()
    context = {'kind': 'global', 'vdom': None}
    inputs = review_worker.execute('prepare_initial_inputs', {
        'context': context, 'selected': ['access_policies'], 'bindUnwrapped': False,
    }, [source])
    binding = {'sourceSha256': digest,
               'contextKey': hashlib.sha256(_canonical(context)).hexdigest(),
               'assessmentDigest': '1' * 64}
    args = {'binding': binding, 'category': 'policies', 'offset': 0, 'limit': 25, 'query': ''}
    assert review_worker.roles('source_rows', args) == (('source', 16 * 1024 * 1024),
                                                        ('analysis_inputs', 16 * 1024 * 1024))
    result = json.loads(review_worker.execute('source_rows', args, [source, inputs]))
    assert result['category'] == 'policies'
    assert result['rows'][0]['cells']['policyId'] == '7'
    assert result['rows'][0]['cells']['name'] == 'lab rule'
    assert result['rows'][0]['cells']['source'] == 'lab host'


def test_source_rows_keep_rejected_declarations_order_and_disclose_only_fixed_cells():
    source = (b'config global\nconfig firewall policy\nedit 4\nset name "first"\n'
              b'set srcaddr "target"\nset nat enable\nset password NOT_FOR_RENDER\nnext\n'
              b'edit 5\nset name "second"\nset groups group1\nset ips-sensor sensor1\n'
              b'set name "' + b'Z' * 520 + b'"\nnext\nend\n'
              b'config firewall proxy-policy\nedit 3\nset name "unsupported"\nnext\nend\n'
              b'config firewall vip\nedit vip1\nset extip 192.0.2.8\n'
              b'set mappedip 10.0.0.8\nnext\nend\nend\n')
    context = {'kind': 'global', 'vdom': None}
    selected = [name for name in assessment_v3._FEATURES if name in ('access_policies', 'nat')]
    inputs = review_worker.execute('prepare_initial_inputs', dict(
        context=context, selected=selected, bindUnwrapped=False), [source])
    binding = dict(sourceSha256=hashlib.sha256(source).hexdigest(),
                   contextKey=hashlib.sha256(_canonical(context)).hexdigest(),
                   assessmentDigest='a' * 64)

    def page(category, offset=0, limit=25, query=''):
        return json.loads(review_worker.execute('source_rows', dict(
            binding=binding, category=category, offset=offset, limit=limit, query=query),
            [source, inputs]))

    policies = page('policies')
    assert (policies['total'], policies['matched']) == (3, 3)
    assert [(r['type'], r['order']) for r in policies['rows']] == [
        ('ipv4-policy', 1), ('ipv4-policy', 2), ('uninterpreted', 1)]
    assert policies['rows'][0]['cells']['enabled'] == 'Not specified'
    assert 'NOT_FOR_RENDER' not in json.dumps(policies)
    assert policies['rows'][1]['cells']['identity'] == 'groups: group1'
    assert policies['rows'][1]['cells']['inspection'] == 'ips-sensor: sensor1'
    assert policies['rows'][1]['limitedFields'] == ['name']
    assert len(policies['rows'][1]['cells']['name']) == 512
    assert page('policies', offset=1, limit=1)['rows'][0]['order'] == 2
    assert page('policies', query='target')['matched'] == 1
    assert [r['type'] for r in page('nat')['rows']] == ['policy-snat', 'vip']
    assert page('routes')['scope'] == 'not_selected'


def _page_fixture(source, selected):
    context = {'kind': 'global', 'vdom': None}
    inputs = review_worker.execute('prepare_initial_inputs', dict(
        context=context, selected=[name for name in assessment_v3._FEATURES if name in selected],
        bindUnwrapped=False), [source])
    binding = dict(sourceSha256=hashlib.sha256(source).hexdigest(),
                   contextKey=hashlib.sha256(_canonical(context)).hexdigest(),
                   assessmentDigest='a' * 64)

    def page(category, **options):
        args = dict(binding=binding, category=category, offset=0, limit=25, query='')
        args.update(options)
        return json.loads(review_worker.execute('source_rows', args, [source, inputs]))
    return page, binding, inputs


def test_all_five_primary_categories_and_nat_declaration_kinds():
    source = b'''config global
config firewall policy
edit 3
set name allow-host
set srcaddr source-object
set groups identity-group
set ips-sensor inspection-profile
set nat enable
set poolname pool-1
next
end
config firewall vip
edit vip-1
set extip 192.0.2.1
set mappedip 10.1.0.1
next
end
config firewall central-snat-map
edit 1
set orig-addr source-object
set dst-addr destination-object
set nat-ippool pool-1
next
end
config firewall address
edit source-object
set subnet 192.0.2.0 255.255.255.0
set password NEVER_VISIBLE
next
end
config firewall service custom
edit https
set tcp-portrange 443
next
end
config system interface
edit port2
set ip 192.0.2.10 255.255.255.0
set vdom customer
next
end
config system zone
edit trusted
set interface port2
next
end
config router static
edit 9
set dst 203.0.113.0 255.255.255.0
set gateway 192.0.2.1
set device port2
set distance 20
next
end
end
# comment NEVER_VISIBLE
'''
    page, binding, _ = _page_fixture(source, assessment_v3._FEATURES)
    assert page('policies')['rows'][0]['cells']['identity'] == 'groups: identity-group'
    assert page('policies')['rows'][0]['cells']['inspection'] == 'ips-sensor: inspection-profile'
    nat = page('nat')
    assert [row['type'] for row in nat['rows']] == ['policy-snat', 'vip', 'central-snat']
    assert nat['rows'][1]['cells']['translatedDestination'] == '10.1.0.1'
    assert nat['rows'][2]['cells']['originalSource'] == 'source-object'
    objects = page('objects')
    assert [row['type'] for row in objects['rows']] == ['address', 'service']
    assert 'NEVER_VISIBLE' not in json.dumps(objects)
    assert [row['type'] for row in page('interfaces')['rows']] == ['interface', 'zone']
    assert page('routes')['rows'][0]['cells']['distance'] == '20'
    assert page('routes')['rows'][0]['cells']['priority'] == 'Not specified'
    assert page('objects')['binding'] == binding
    assert page('objects', offset=1, limit=1)['rows'][0]['type'] == 'service'
    search = page('objects', query='HTTPS')
    assert (search['total'], search['matched'], len(search['rows'])) == (2, 1, 1)
    assert page('objects', offset=1, limit=1, query='HTTPS')['rows'] == []


def test_policy_reference_boundaries_negation_and_disabled_nat_are_explicit():
    source = b'''config global
config firewall policy
edit 17
set name "first"
set srcaddr "A B" C
set srcaddr-negate enable
set dstaddr A "B C"
set dstaddr-negate disable
set service HTTPS SSH
unset service-negate
set nat disable
next
edit 18
set name "second"
set nat enable
set srcaddr A "B C"
set srcaddr-negate enable
next
edit 19
unset nat
next
end
end
'''
    page, _, _ = _page_fixture(source, ('access_policies', 'nat'))
    policy = page('policies')['rows'][0]
    assert policy['cells']['policyId'] == '17'
    assert policy['cells']['source'] == '["A B", "C"] | srcaddr-negate: enable'
    assert policy['cells']['destination'] == '["A", "B C"] | dstaddr-negate: disable'
    assert policy['cells']['service'] == '["HTTPS", "SSH"] | service-negate: unset'
    assert page('policies')['rows'][1]['cells']['source'] == '["A", "B C"] | srcaddr-negate: enable'
    nat = page('nat')['rows']
    assert [(r['type'], r['order']) for r in nat] == [
        ('uninterpreted', 1), ('policy-snat', 2), ('uninterpreted', 3)]
    assert nat[0]['cells']['mode'] == 'nat: disable'
    assert nat[0]['cells']['originalSource'] == '["A B", "C"] | srcaddr-negate: enable'
    assert nat[2]['cells']['mode'] == 'nat: unset'


def test_search_cannot_probe_truncated_suffix():
    source = (b'config global\nconfig firewall address\nedit long\n'
              b'set fqdn "' + b'a' * 530 + b'HIDDEN_SUFFIX"\nnext\nend\nend\n')
    page, _, _ = _page_fixture(source, ('network_objects',))
    row = page('objects')['rows'][0]
    assert row['limitedFields'] == ['value']
    assert len(row['cells']['value']) == 512
    assert page('objects', query='HIDDEN_SUFFIX')['matched'] == 0
    assert page('objects', query='aaaa')['matched'] == 1


@pytest.mark.parametrize('change', [
    {'offset': -1}, {'limit': 26}, {'query': 'x' * 161}, {'category': 'secret'},
    {'binding': {'sourceSha256': '0' * 64, 'contextKey': '0' * 64, 'assessmentDigest': 'a' * 64}},
])
def test_worker_rejects_invalid_requests_and_binding(change):
    source = b'config global\nconfig firewall address\nedit host\nnext\nend\nend\n'
    page, binding, inputs = _page_fixture(source, ('network_objects',))
    args = dict(binding=binding, category='objects', offset=0, limit=25, query='')
    args.update(change)
    with pytest.raises(review_worker.WorkerError):
        review_worker.execute('source_rows', args, [source, inputs])


def test_vdom_scope_uses_only_explicit_interface_assignment():
    source = b'''config global
config system interface
edit kept
set vdom LAB
next
edit excluded
set vdom OTHER
next
end
end
config vdom
edit LAB
config firewall policy
edit 1
set srcaddr host
next
end
next
end
'''
    context = {'kind': 'vdom', 'vdom': 'LAB'}
    inputs = review_worker.execute('prepare_initial_inputs', dict(context=context,
        selected=[name for name in assessment_v3._FEATURES if name in ('interfaces_zones', 'access_policies')],
        bindUnwrapped=False), [source])
    binding = dict(sourceSha256=hashlib.sha256(source).hexdigest(),
                   contextKey=hashlib.sha256(_canonical(context)).hexdigest(),
                   assessmentDigest='a' * 64)
    def rows(category):
        return json.loads(review_worker.execute('source_rows', dict(binding=binding,
            category=category, offset=0, limit=25, query=''), [source, inputs]))['rows']
    assert [row['cells']['name'] for row in rows('interfaces')] == ['kept']
    assert rows('policies')[0]['cells']['source'] == 'host'


def test_worker_rejects_inputs_for_another_source_or_context():
    source = b'config global\nconfig firewall address\nedit host\nnext\nend\nend\n'
    _, binding, inputs = _page_fixture(source, ('network_objects',))
    args = dict(binding=binding, category='objects', offset=0, limit=25, query='')
    with pytest.raises(review_worker.WorkerError):
        review_worker.execute('source_rows', args, [source + b'\n', inputs])
    with pytest.raises(review_worker.WorkerError):
        review_worker.execute('source_rows', args, [source, inputs.replace(b'"global"', b'"vdom"')])
