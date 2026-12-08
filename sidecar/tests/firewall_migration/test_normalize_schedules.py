"""Synthetic local-calendar schedule declarations, not target time ranges."""
import pytest

from ccie_sidecar.firewall_migration.fortios import parse_config
from ccie_sidecar.firewall_migration.normalize import SourceScope, NormalizationError
from ccie_sidecar.firewall_migration import schedules as s

BLUE = SourceScope('vdom', 'blue')
FEATURES = ('network_objects', 'service_objects', 'interfaces_zones', 'static_routes',
            'access_policies', 'nat', 'identity', 'inspection')


def scope(*active):
    return dict(version=1, kind='scope', selected=list(active), approved_dependencies=[],
                excluded=[f for f in FEATURES if f not in active])


def entry(name='office', fields='set day monday wednesday friday\nset start 09:00\nset end 17:00\n'):
    return f'edit "{name}"\n{fields}next\n'


def table(body, kind='recurring'):
    return f'config firewall schedule {kind}\n{body}end\n'


def wrapped(text):
    return 'config vdom\nedit blue\n' + text + 'next\nend\n'


def assess(text, decisions=None, selection=None, selected=BLUE):
    return s.assess_schedules(parse_config(text), selected_scope=selected,
        scope=scope('access_policies') if selection is None else selection, decisions=decisions)


def codes(result):
    return {issue.code for issue in result.issues}


def identity(parsed, name='office'):
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    return next(item.item_id for item in result.items if item.key == name)


def answered(parsed, *, zone='UTC', enabled=True, kind='recurring', name='office', policy=None):
    item_id = identity(parsed, name)
    return s.ScheduleDecisions(parsed.sha256,
        contexts=(s.ScheduleContextDecision(item_id, enabled, zone if kind != 'group' else None),),
        recurring_ends=(s.RecurringEndDecision(item_id, 'local_hhmm'),) if kind == 'recurring' else (),
        group_meanings=(s.GroupMeaningDecision(item_id, 'symbolic_union'),) if kind == 'group' else (),
        clock_policies=(policy,) if policy else ())


def test_recurring_days_times_source_spans_and_operator_end_interpretation():
    text = wrapped(table(entry()))
    parsed = parse_config(text)
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    assert {'unknown_timezone', 'unknown_status', 'unknown_recurring_end_semantics'} <= codes(before)
    answers = answered(parsed)
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert not result.blocked and result.assessment_only
    resource = result.resources[0]
    assert resource.kind == 'recurring' and resource.days == ('monday', 'wednesday', 'friday')
    assert resource.start == s.WallTime(9, 0) and resource.end == s.WallTime(17, 0)
    assert resource.clock.zone_name == 'UTC' and resource.clock.dst_semantics == 'fixed_clock'
    assert not resource.absolute_resolved and not resource.effective_resolved
    assert resource.end_provenance == 'operator'
    assert result.dependency_features == ('access_policies',)
    field = next(f for f in result.items[0].fields if f.name == 'end')
    assert field.node.tokens == ('set', 'end', '17:00')
    assert result.source.source[field.node.span.byte_start:field.node.span.byte_end] == b'set end 17:00\n'
    assert result.decisions == answers and result.items[0].omitted_defaults == 'unknown'


def test_onetime_exact_time_then_date_grammar_leap_day_and_explicit_end_date():
    fields = 'set start 22:00 2024/02/29\nset end 01:30 2024/03/01\n'
    parsed = parse_config(wrapped(table(entry(fields=fields), 'onetime')))
    answers = answered(parsed, kind='onetime')
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('nat'), decisions=answers)
    resource = result.resources[0]
    assert not result.blocked and resource.kind == 'onetime'
    assert resource.start == s.WallDateTime(2024, 2, 29, 22, 0)
    assert resource.end == s.WallDateTime(2024, 3, 1, 1, 30)
    assert resource.clock.basis == 'local_wall_clock'
    assert result.dependency_features == ('nat',) and not resource.absolute_resolved


@pytest.mark.parametrize('start,end,code', [('17:00', '09:00', 'overnight_semantics_unverified'),
                                           ('09:00', '09:00', 'equal_boundary_semantics_unverified'),
                                           ('00:00', '24:00', 'end_24_semantics_unverified'),
                                           ('0', '17:00', 'zero_time_semantics_unverified'),
                                           ('24:00', '17:00', 'invalid_time'),
                                           ('09:60', '17:00', 'invalid_time'),
                                           ('9:00', '17:00', 'invalid_time'),
                                           ('09:00 extra', '17:00', 'invalid_time')])
def test_recurring_ambiguous_or_invalid_ranges_never_shift_days(start, end, code):
    parsed = parse_config(wrapped(table(entry(fields=f'set day monday\nset start {start}\nset end {end}\n'))))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed))
    assert code in codes(result) and result.blocked and not result.resources


@pytest.mark.parametrize('start,end,code', [('09:00 2023/02/29', '17:00 2023/03/01', 'invalid_date'),
                                           ('09:00 2024/13/01', '17:00 2024/12/01', 'invalid_date'),
                                           ('09:00 0000/01/01', '17:00 2024/01/01', 'invalid_date'),
                                           ('09:00 2024/1/01', '17:00 2024/01/01', 'invalid_date'),
                                           ('2024/01/01 09:00', '17:00 2024/01/01', 'invalid_time'),
                                           ('09:00', '17:00 2024/01/01', 'invalid_date'),
                                           ('17:00 2024/01/02', '09:00 2024/01/01', 'backwards_interval'),
                                           ('09:00 2024/01/01', '09:00 2024/01/01', 'equal_boundary_semantics_unverified'),
                                           ('09:00 2024/01/01', '24:00 2024/01/01', 'end_24_semantics_unverified')])
def test_onetime_calendar_validation_no_swapping_or_coercion(start, end, code):
    parsed = parse_config(wrapped(table(entry(fields=f'set start {start}\nset end {end}\n'), 'onetime')))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed, kind='onetime'))
    assert code in codes(result) and not result.resources


@pytest.mark.parametrize('days', ['all', 'always', 'none', 'Monday', 'monday monday', 'monday mystery'])
def test_day_tokens_are_never_implicitly_every_day(days):
    parsed = parse_config(wrapped(table(entry(fields=f'set day {days}\nset start 09:00\nset end 17:00\n'))))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed))
    assert result.blocked and not result.resources


def test_missing_day_times_status_and_clock_need_typed_source_bound_answers():
    parsed = parse_config(wrapped(table(entry(fields=''))))
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    assert {'unknown_day', 'unknown_start', 'unknown_end', 'unknown_timezone', 'unknown_status'} <= codes(before)
    item_id = identity(parsed)
    answers = s.ScheduleDecisions(parsed.sha256,
        contexts=(s.ScheduleContextDecision(item_id, True, 'UTC'),),
        days=(s.MissingDaysDecision(item_id, ('monday',)),),
        times=(s.MissingTimeDecision(item_id, 'start', s.WallTime(9, 0)), s.MissingTimeDecision(item_id, 'end', s.WallTime(17, 0))),
        recurring_ends=(s.RecurringEndDecision(item_id, 'local_hhmm'),))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert not result.blocked and len(result.resources) == 1
    assert {f.name for f in result.items[0].fields if f.node is None and f.provenance == 'operator'} >= {'day', 'start', 'end', 'status', 'timezone'}


def test_named_zone_keeps_wall_clock_and_questions_without_host_timezone_or_fold_choice():
    fields = 'set start 01:30 2024/11/03\nset end 02:30 2024/11/03\n'
    parsed = parse_config(wrapped(table(entry(fields=fields), 'onetime')))
    answer = answered(parsed, kind='onetime', zone='America/New_York')
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answer)
    assert 'local_clock_policy_unverified' in codes(result) and result.blocked
    resource = result.resources[0]  # Valid literal declaration, not effective/absolute resolution.
    assert resource.start.hour == 1 and resource.start.minute == 30
    assert resource.clock.zone_name == 'America/New_York' and resource.clock.dst_semantics == 'unverified'
    assert not resource.absolute_resolved and not resource.effective_resolved


def test_operator_verified_clock_policy_is_provenance_not_conversion_or_device_proof():
    fields = 'set start 02:30 2024/03/10\nset end 04:00 2024/03/10\n'
    parsed = parse_config(wrapped(table(entry(fields=fields), 'onetime')))
    item_id = identity(parsed)
    policy = s.ClockPolicyDecision(item_id, True, 'second', 'reject')
    answer = answered(parsed, kind='onetime', zone='America/New_York', policy=policy)
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answer)
    assert not result.blocked
    resource = result.resources[0]
    assert resource.clock.dst_semantics == 'operator_attested'
    assert resource.start.hour == 2 and resource.start.minute == 30
    assert not resource.absolute_resolved and not resource.effective_resolved
    assert resource.clock_policy == policy
    negative = s.ClockPolicyDecision(item_id, False)
    blocked = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'),
        decisions=answered(parsed, kind='onetime', zone='America/New_York', policy=negative))
    assert 'local_clock_policy_unverified' in codes(blocked) and blocked.resources[0].start == resource.start


@pytest.mark.parametrize('zone', ['UTC', 'UTC+05:30', 'UTC-04:00'])
def test_fixed_clock_intent_requires_explicit_binding_but_has_no_dst(zone):
    parsed = parse_config(wrapped(table(entry())))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed, zone=zone))
    assert not result.blocked and result.resources[0].clock.dst_semantics == 'fixed_clock'
    assert result.resources[0].clock.zone_name == zone
    assert not result.resources[0].absolute_resolved


def test_global_numeric_timezone_is_inventoried_not_mapped_or_inherited():
    source = 'config global\nconfig system global\nset timezone 04\nend\nend\n' + wrapped(table(entry()))
    result = assess(source)
    assert 'unknown_timezone' in codes(result) and not result.resources
    assert any(f.node.tokens == ('set', 'timezone', '04') for t in result.tables for f in t.fields)
    parsed = parse_config(source)
    with pytest.raises(NormalizationError):
        s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed, zone='04'))


def test_symbolic_forward_groups_union_without_always_builtin_or_flattening():
    text = wrapped(table('edit outer\nset member inner office\nnext\nedit inner\nset member office\nnext\n', 'group') + table(entry()))
    parsed = parse_config(text)
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    ids = {i.key: i.item_id for i in before.items}
    answers = s.ScheduleDecisions(parsed.sha256,
        contexts=tuple(s.ScheduleContextDecision(ids[name], True, 'UTC' if name == 'office' else None) for name in ('outer', 'inner', 'office')),
        recurring_ends=(s.RecurringEndDecision(ids['office'], 'local_hhmm'),),
        group_meanings=tuple(s.GroupMeaningDecision(ids[name], 'symbolic_union') for name in ('outer', 'inner')))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert not result.blocked and [r.name for r in result.resources] == ['outer', 'inner', 'office']
    assert [m.name for m in result.resources[0].members] == ['inner', 'office']
    assert result.resources[0].days == () and result.resources[0].start is None


@pytest.mark.parametrize('body,expected', [('edit g\nset member always\nnext\n', 'missing_member'),
                                          ('edit g\nnext\n', 'missing_member'),
                                          ('edit a\nset member b\nnext\nedit b\nset member a\nnext\n', 'cyclic_group_dependency'),
                                          ('edit same\nset member always\nnext\nedit same\nset member always\nnext\n', 'duplicate_name')])
def test_missing_empty_builtin_duplicate_and_cyclic_groups_never_any(body, expected):
    parsed = parse_config(wrapped(table(body, 'group')))
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    ids = [i.item_id for i in before.items]
    answers = s.ScheduleDecisions(parsed.sha256,
        contexts=tuple(s.ScheduleContextDecision(i, True) for i in ids),
        group_meanings=tuple(s.GroupMeaningDecision(i, 'symbolic_union') for i in ids))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert expected in codes(result) and not result.resources


def test_scopes_exclusion_dependencies_and_unknown_inventory():
    source = table(entry()) + 'config vpn mystery\nedit SECRET\nset future field\nnext\nend\n'
    parsed = parse_config(source)
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    assert 'unresolved_scope' in codes(before) and not before.resources
    partial = answered(parsed)
    bound = s.ScheduleDecisions(parsed.sha256, unscoped_binding=BLUE, contexts=partial.contexts, recurring_ends=partial.recurring_ends)
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies', 'nat'), decisions=bound)
    assert result.dependency_features == ('access_policies', 'nat') and len(result.resources) == 1
    assert result.items[0].source_scope == SourceScope('unresolved') and result.items[0].scope_provenance == 'operator'
    assert any(item.key == 'SECRET' for item in result.items)
    inactive = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('network_objects'), decisions=bound)
    assert not inactive.resources and not inactive.dependency_features
    assert inactive.items[0].disposition == 'not_selected'
    global_source = 'config global\n' + table(entry()) + 'end\n'
    global_parsed = parse_config(global_source)
    answers = answered(global_parsed)
    assert not s.assess_schedules(global_parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers).resources
    assert len(s.assess_schedules(global_parsed, selected_scope=SourceScope('global'), scope=scope('access_policies'), decisions=answers).resources) == 1


@pytest.mark.parametrize('extra', ['set start 09:00\n', 'unset day\n', 'append day tuesday\n',
                                   'set timezone UTC\n', 'set status enable\n', 'set expiration-days 1\n'])
def test_mutations_duplicate_and_unknown_material_fields_block(extra):
    fields = 'set day monday\nset start 09:00\nset end 17:00\n' + extra
    parsed = parse_config(wrapped(table(entry(fields=fields))))
    if extra.startswith(('set timezone', 'set status')):
        # A context answer must not override explicit yet unsupported source fields.
        with pytest.raises(NormalizationError):
            s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed))
    else:
        result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed))
        assert result.blocked and not result.resources


def test_metadata_and_table_root_mutations_are_accounted():
    fields = 'set day monday\nset start 09:00\nset end 17:00\nset comment synthetic\nset uuid synthetic\nset color 3\n'
    parsed = parse_config(wrapped(table(entry(fields=fields))))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed))
    assert {f.name for f in result.items[0].fields if f.disposition == 'retained_metadata'} == {'comment', 'uuid', 'color'}
    for text in ('rename blue to red\n' + wrapped(table(entry())), wrapped(table(entry() + 'delete office\n'))):
        parsed = parse_config(text)
        result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answered(parsed))
        assert result.blocked and not result.resources


def test_stale_unknown_duplicate_and_explicit_override_decisions_reject():
    parsed = parse_config(wrapped(table(entry())))
    item_id = identity(parsed)
    for answers in (s.ScheduleDecisions('0' * 64),
                    s.ScheduleDecisions(parsed.sha256, contexts=(s.ScheduleContextDecision('0' * 64, True, 'UTC'),)),
                    s.ScheduleDecisions(parsed.sha256, days=(s.MissingDaysDecision(item_id, ('tuesday',)),)),
                    s.ScheduleDecisions(parsed.sha256, times=(s.MissingTimeDecision(item_id, 'start', s.WallTime(8, 0)),)),
                    s.ScheduleDecisions(parsed.sha256, contexts=(s.ScheduleContextDecision(item_id, True, 'UTC'),) * 2)):
        with pytest.raises(NormalizationError) as caught:
            s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
        assert caught.value.code in ('stale_decision', 'invalid_decision') and caught.value.__context__ is None


@pytest.mark.parametrize('value', [s.WallTime(True, 0), s.WallTime(9.0, 0), s.WallTime(24, 0),
                                   s.WallTime(9, 60), s.WallDateTime(True, 1, 1, 9, 0),
                                   s.WallDateTime(2024, 2, 30, 9, 0), 0, True, 9.0])
def test_bad_typed_calendar_defaults_reject_without_offset_coercion(value):
    parsed = parse_config(wrapped(table(entry(fields=''))))
    answers = s.ScheduleDecisions(parsed.sha256, times=(s.MissingTimeDecision(identity(parsed), 'start', value),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert caught.value.code == 'invalid_decision'


@pytest.mark.parametrize('name,cap', [('MAX_DECISIONS', 0), ('MAX_REFERENCES', 0)])
def test_fixed_schedule_bounds(name, cap, monkeypatch):
    parsed = parse_config(wrapped(table('edit g\nset member missing\nnext\n', 'group')))
    item_id = identity(parsed, 'g')
    answers = s.ScheduleDecisions(parsed.sha256, contexts=(s.ScheduleContextDecision(item_id, True),),
                                 group_meanings=(s.GroupMeaningDecision(item_id, 'symbolic_union'),))
    monkeypatch.setattr(s, name, cap)
    with pytest.raises(NormalizationError) as caught:
        s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert caught.value.code == 'assessment_limit'


def test_disabled_schedule_keeps_fields_and_is_never_replaced_by_always():
    parsed = parse_config(wrapped(table(entry())))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'),
                               decisions=answered(parsed, enabled=False))
    assert not result.resources[0].enabled
    assert result.resources[0].days == ('monday', 'wednesday', 'friday')
    assert result.resources[0].start == s.WallTime(9, 0)


@pytest.mark.parametrize('enabled,zone', [(1, 'UTC'), (True, True), (True, 0), (True, 'UTC+24:00'),
                                         (True, 'UTC+01:60'), (True, '../../local')])
def test_invalid_context_types_and_offsets_reject(enabled, zone):
    parsed = parse_config(wrapped(table(entry())))
    answers = s.ScheduleDecisions(parsed.sha256, contexts=(s.ScheduleContextDecision(identity(parsed), enabled, zone),))
    with pytest.raises(NormalizationError) as caught:
        s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert caught.value.code == 'invalid_decision' and caught.value.__context__ is None


def test_unsupported_type_and_negative_group_meaning_stay_visible():
    unknown = assess(wrapped(table(entry(fields='set future value\n'), 'future')))
    assert 'unsupported_schedule_table' in codes(unknown) and not unknown.resources
    parsed = parse_config(wrapped(table('edit g\nset member office\nnext\n', 'group') + table(entry())))
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    ids = {i.key: i.item_id for i in before.items}
    answers = s.ScheduleDecisions(parsed.sha256,
        contexts=(s.ScheduleContextDecision(ids['g'], True), s.ScheduleContextDecision(ids['office'], True, 'UTC')),
        group_meanings=(s.GroupMeaningDecision(ids['g'], 'not_union'),),
        recurring_ends=(s.RecurringEndDecision(ids['office'], 'local_hhmm'),))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert 'unknown_group_membership_semantics' in codes(result)
    assert [r.name for r in result.resources] == ['office']


def test_long_group_chain_is_iterative_and_preserves_symbolic_edges():
    groups = ''.join(f'edit g{i}\nset member g{i+1}\nnext\n' for i in range(1050))
    groups += 'edit g1050\nset member office\nnext\n'
    parsed = parse_config(wrapped(table(groups, 'group') + table(entry())))
    before = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'))
    ids = {i.key: i.item_id for i in before.items}
    answers = s.ScheduleDecisions(parsed.sha256,
        contexts=tuple(s.ScheduleContextDecision(i, True, 'UTC' if key == 'office' else None) for key, i in ids.items()),
        group_meanings=tuple(s.GroupMeaningDecision(i, 'symbolic_union') for key, i in ids.items() if key != 'office'),
        recurring_ends=(s.RecurringEndDecision(ids['office'], 'local_hhmm'),))
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answers)
    assert not result.blocked and len(result.resources) == 1052
    assert sum(len(r.members) for r in result.resources) == 1051


def test_private_reprs_and_safe_errors():
    parsed = parse_config(wrapped(table(entry('SECRET'))))
    answer = answered(parsed, name='SECRET')
    result = s.assess_schedules(parsed, selected_scope=BLUE, scope=scope('access_policies'), decisions=answer)
    for value in (result, result.resources[0], result.resources[0].clock, result.items[0], result.items[0].fields[0],
                  s.WallTime(9, 0), s.WallDateTime(2024, 1, 1, 9, 0)):
        assert 'SECRET' not in repr(value)
    invalid = scope('access_policies')
    invalid['selected'].append('SECRET')
    with pytest.raises(NormalizationError) as caught:
        assess('', selection=invalid)
    assert 'SECRET' not in repr(caught.value) and caught.value.__context__ is None
