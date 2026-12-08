"""Pure local-wall-clock schedule assessment, never target time-range output."""
from collections import defaultdict
from dataclasses import dataclass, field, replace
from datetime import date
import re

from .fortios import ParsedConfig, Span
from .normalize import (
    SourceScope, FeatureSelection, FieldAccounting, InventoryItem, TableInventory,
    MemberReference, NormalizationError, _inputs, _inventory, _scope_valid,
    _scope_mutations, _identity, _resolve_groups,
)

MAX_DECISIONS = 100_000
MAX_REFERENCES = 500_000
_BASE = ('firewall', 'schedule')
_KINDS = ('recurring', 'onetime', 'group')
_DAYS = ('sunday', 'monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday')


@dataclass(frozen=True, slots=True)
class WallTime:
    hour: int = field(repr=False)
    minute: int = field(repr=False)


@dataclass(frozen=True, slots=True)
class WallDateTime:
    year: int = field(repr=False)
    month: int = field(repr=False)
    day: int = field(repr=False)
    hour: int = field(repr=False)
    minute: int = field(repr=False)


@dataclass(frozen=True, slots=True)
class ScheduleContextDecision:
    item_id: str = field(repr=False)
    enabled: bool = field(repr=False)
    timezone_name: str | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class MissingDaysDecision:
    item_id: str = field(repr=False)
    days: tuple[str, ...] = field(repr=False)


@dataclass(frozen=True, slots=True)
class MissingTimeDecision:
    item_id: str = field(repr=False)
    field_name: str = field(repr=False)
    value: WallTime | WallDateTime = field(repr=False)


@dataclass(frozen=True, slots=True)
class RecurringEndDecision:
    item_id: str = field(repr=False)
    meaning: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class GroupMeaningDecision:
    item_id: str = field(repr=False)
    meaning: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class ClockPolicyDecision:
    item_id: str = field(repr=False)
    verified: bool
    fold_policy: str | None = field(default=None, repr=False)
    gap_policy: str | None = field(default=None, repr=False)


@dataclass(frozen=True, slots=True)
class ScheduleDecisions:
    source_sha256: str = field(repr=False)
    unscoped_binding: SourceScope | None = field(default=None, repr=False)
    contexts: tuple[ScheduleContextDecision, ...] = field(default=(), repr=False)
    days: tuple[MissingDaysDecision, ...] = field(default=(), repr=False)
    times: tuple[MissingTimeDecision, ...] = field(default=(), repr=False)
    recurring_ends: tuple[RecurringEndDecision, ...] = field(default=(), repr=False)
    group_meanings: tuple[GroupMeaningDecision, ...] = field(default=(), repr=False)
    clock_policies: tuple[ClockPolicyDecision, ...] = field(default=(), repr=False)


@dataclass(frozen=True, slots=True)
class ClockIntent:
    zone_name: str = field(repr=False)
    dst_semantics: str
    fixed_offset_minutes: int | None = field(default=None, repr=False)
    basis: str = 'local_wall_clock'
    zone_verified: bool = False


@dataclass(frozen=True, slots=True)
class ScheduleResource:
    item_id: str = field(repr=False)
    name: str = field(repr=False)
    kind: str
    enabled: bool = field(repr=False)
    days: tuple[str, ...] = field(default=(), repr=False)
    start: WallTime | WallDateTime | None = field(default=None, repr=False)
    end: WallTime | WallDateTime | None = field(default=None, repr=False)
    clock: ClockIntent | None = field(default=None, repr=False)
    end_provenance: str = 'explicit'
    clock_policy: ClockPolicyDecision | None = field(default=None, repr=False)
    members: tuple[MemberReference, ...] = field(default=(), repr=False)
    boundary_semantics: str = 'unverified'
    effective_resolved: bool = False
    absolute_resolved: bool = False


@dataclass(frozen=True, slots=True)
class ScheduleIssue:
    code: str
    source_id: str = field(repr=False)
    span: Span
    field_name: str | None = field(default=None, repr=False)
    resolution_only: bool = False
    blocking: bool = True


@dataclass(frozen=True, slots=True)
class ScheduleAssessment:
    source: ParsedConfig = field(repr=False)
    selected_scope: SourceScope = field(repr=False)
    selection: FeatureSelection
    dependency_features: tuple[str, ...]
    decisions: ScheduleDecisions | None = field(repr=False)
    tables: tuple[TableInventory, ...] = field(repr=False)
    items: tuple[InventoryItem, ...] = field(repr=False)
    resources: tuple[ScheduleResource, ...] = field(repr=False)
    issues: tuple[ScheduleIssue, ...] = field(repr=False)
    blocked: bool
    assessment_only: bool = True


def _is_schedule(path):
    return path[:2] == _BASE


def _time_value(tokens, is_end):
    if tokens == ('0',):
        return None, 'zero_time_semantics_unverified'
    if tokens == ('24:00',) and is_end:
        return None, 'end_24_semantics_unverified'
    if len(tokens) != 1 or re.fullmatch(r'[0-9]{2}:[0-9]{2}', tokens[0]) is None:
        return None, 'invalid_time'
    hour, minute = map(int, tokens[0].split(':'))
    if hour > 23 or minute > 59:
        return None, 'invalid_time'
    return WallTime(hour, minute), None


def _dated_value(tokens, is_end):
    clock, error = _time_value(tokens[:1], is_end)
    if error:
        return None, error
    if len(tokens) != 2 or re.fullmatch(r'[0-9]{4}/[0-9]{2}/[0-9]{2}', tokens[1]) is None:
        return None, 'invalid_date'
    year, month, day = map(int, tokens[1].split('/'))
    try:
        date(year, month, day)
    except ValueError:
        return None, 'invalid_date'
    return WallDateTime(year, month, day, clock.hour, clock.minute), None


def _typed_time(value, kind):
    expected = WallTime if kind == 'recurring' else WallDateTime
    if type(value) is not expected:
        return False
    parts = (value.hour, value.minute) if kind == 'recurring' else (
        value.year, value.month, value.day, value.hour, value.minute)
    if any(type(part) is not int for part in parts) or not 0 <= value.hour <= 23 or not 0 <= value.minute <= 59:
        return False
    if kind == 'onetime':
        try:
            date(value.year, value.month, value.day)
        except (ValueError, OverflowError):
            return False
    return True


def _valid_days(days):
    return (type(days) is tuple and 0 < len(days) <= 7 and
            all(type(day) is str and day in _DAYS for day in days) and len(set(days)) == len(days))


def _zone(name):
    if type(name) is not str or not 0 < len(name) <= 128:
        return None
    if name == 'UTC':
        return ClockIntent(name, 'fixed_clock', 0)
    match = re.fullmatch(r'UTC([+-])([0-9]{2}):([0-9]{2})', name)
    if match:
        hour, minute = int(match[2]), int(match[3])
        if hour > 23 or minute > 59:
            return None
        offset = (hour * 60 + minute) * (1 if match[1] == '+' else -1)
        return ClockIntent(name, 'fixed_clock', offset)
    if re.fullmatch(r'[A-Za-z][A-Za-z0-9_+-]*(?:/[A-Za-z][A-Za-z0-9_+-]*)*', name):
        return ClockIntent(name, 'unverified')
    return None


def _preflight(parsed, decisions):
    if decisions is None:
        return
    if type(decisions) is not ScheduleDecisions:
        raise NormalizationError('invalid_decision')
    if decisions.source_sha256 != parsed.sha256:
        raise NormalizationError('stale_decision')
    if decisions.unscoped_binding is not None and not _scope_valid(decisions.unscoped_binding):
        raise NormalizationError('invalid_decision')
    groups = (decisions.contexts, decisions.days, decisions.times, decisions.recurring_ends,
              decisions.group_meanings, decisions.clock_policies)
    if any(type(group) is not tuple for group in groups):
        raise NormalizationError('invalid_decision')
    if sum(map(len, groups)) + (decisions.unscoped_binding is not None) > MAX_DECISIONS:
        raise NormalizationError('assessment_limit')


def _decision_maps(decisions, items, tables):
    contexts, days, times, ends, groups, policies = {}, {}, {}, {}, {}, {}
    if decisions is None:
        return contexts, days, times, ends, groups, policies
    types = (ScheduleContextDecision, MissingDaysDecision, MissingTimeDecision,
             RecurringEndDecision, GroupMeaningDecision, ClockPolicyDecision)
    collections = (decisions.contexts, decisions.days, decisions.times,
                   decisions.recurring_ends, decisions.group_meanings, decisions.clock_policies)
    for expected, answers in zip(types, collections):
        for answer in answers:
            if type(answer) is not expected or type(answer.item_id) is not str or answer.item_id not in items:
                raise NormalizationError('invalid_decision')
            item = items[answer.item_id]
            path = tables[item.table_id].path
            if len(path) != 3 or path[:2] != _BASE or path[-1] not in _KINDS:
                raise NormalizationError('invalid_decision')
            kind = path[-1]
            if expected is ScheduleContextDecision:
                if (answer.item_id in contexts or type(answer.enabled) is not bool
                        or any(f.name in ('status', 'timezone') for f in item.fields)
                        or kind == 'group' and answer.timezone_name is not None
                        or answer.timezone_name is not None and _zone(answer.timezone_name) is None):
                    raise NormalizationError('invalid_decision')
                contexts[answer.item_id] = answer
            elif expected is MissingDaysDecision:
                if (kind != 'recurring' or answer.item_id in days or not _valid_days(answer.days)
                        or any(f.name == 'day' for f in item.fields)):
                    raise NormalizationError('invalid_decision')
                days[answer.item_id] = answer.days
            elif expected is MissingTimeDecision:
                if (kind == 'group' or type(answer.field_name) is not str or answer.field_name not in ('start', 'end')
                        or not _typed_time(answer.value, kind) or (answer.item_id, answer.field_name) in times
                        or any(f.name == answer.field_name for f in item.fields)):
                    raise NormalizationError('invalid_decision')
                times[(answer.item_id, answer.field_name)] = answer.value
            elif expected is RecurringEndDecision:
                if kind != 'recurring' or answer.item_id in ends or answer.meaning != 'local_hhmm':
                    raise NormalizationError('invalid_decision')
                ends[answer.item_id] = answer.meaning
            elif expected is GroupMeaningDecision:
                if (kind != 'group' or answer.item_id in groups
                        or answer.meaning not in ('symbolic_union', 'unknown', 'not_union')):
                    raise NormalizationError('invalid_decision')
                groups[answer.item_id] = answer.meaning
            else:
                context = contexts.get(answer.item_id)
                clock = _zone(context.timezone_name) if context else None
                if (kind == 'group' or answer.item_id in policies or type(answer.verified) is not bool
                        or clock is None or clock.dst_semantics == 'fixed_clock'
                        or answer.fold_policy not in (None, 'first', 'second', 'both', 'reject')
                        or answer.gap_policy not in (None, 'skip', 'reject')
                        or answer.verified and (answer.fold_policy is None or answer.gap_policy is None)):
                    raise NormalizationError('invalid_decision')
                policies[answer.item_id] = answer
    return contexts, days, times, ends, groups, policies


def _literal_resource(item, kind, values, answers, accounting, add):
    contexts, default_days, default_times, ends, _, policies = answers
    context = contexts.get(item.item_id)
    enabled = context.enabled if context else False
    if context is None:
        add('unknown_status', item, 'status')
    accounting.append(FieldAccounting('status', None, 'normalized' if context else 'blocked',
                                      'operator' if context else 'unknown'))
    clock = _zone(context.timezone_name) if context and context.timezone_name is not None else None
    policy = policies.get(item.item_id)
    if clock is None:
        add('unknown_timezone', item, 'timezone')
    elif clock.dst_semantics == 'unverified':
        if policy is not None and policy.verified:
            clock = replace(clock, dst_semantics='operator_attested')
        else:
            add('local_clock_policy_unverified', item, 'timezone', resolution_only=True)
    accounting.append(FieldAccounting('timezone', None, 'normalized' if clock else 'blocked',
                                      'operator' if clock else 'unknown'))
    days = ()
    if kind == 'recurring':
        days = values.get('day', default_days.get(item.item_id, ()))
        if not days:
            add('unknown_day', item, 'day')
        elif not _valid_days(days):
            add('invalid_day', item, 'day')
        if 'day' not in values:
            accounting.append(FieldAccounting('day', None, 'normalized' if _valid_days(days) else 'blocked',
                                              'operator' if item.item_id in default_days else 'unknown'))
        if item.item_id not in ends:
            add('unknown_recurring_end_semantics', item, 'end')
    endpoints = []
    for name in ('start', 'end'):
        if name in values:
            parser = _time_value if kind == 'recurring' else _dated_value
            value, error = parser(values[name], name == 'end')
            if error:
                add(error, item, name)
        else:
            value = default_times.get((item.item_id, name))
            if value is None:
                add('unknown_' + name, item, name)
            accounting.append(FieldAccounting(name, None, 'normalized' if value else 'blocked',
                                              'operator' if value else 'unknown'))
        endpoints.append(value)
    start, end = endpoints
    if start is None or end is None or clock is None or context is None:
        return None
    order = (lambda v: (v.hour, v.minute)) if kind == 'recurring' else (
        lambda v: (v.year, v.month, v.day, v.hour, v.minute))
    if order(start) == order(end):
        add('equal_boundary_semantics_unverified', item)
    elif order(start) > order(end):
        add('overnight_semantics_unverified' if kind == 'recurring' else 'backwards_interval', item)
    return ScheduleResource(item.item_id, item.key, kind, enabled, days, start, end, clock,
                            'operator' if kind == 'recurring' else 'explicit', policy)


def assess_schedules(parsed: ParsedConfig, *, selected_scope: SourceScope, scope: dict,
                     decisions: ScheduleDecisions | None = None) -> ScheduleAssessment:
    """Assess source wall-clock intent; no timezone lookup or effective proof."""
    selection = _inputs(parsed, selected_scope, scope, None)
    _preflight(parsed, decisions)
    tables, items = _inventory(parsed, decisions.unscoped_binding if decisions else None)
    tables_by_id = {table.table_id: table for table in tables}
    by_id = {item.item_id: item for item in items}
    answers = _decision_maps(decisions, by_id, tables_by_id)
    dependencies = tuple(f for f in ('access_policies', 'nat')
                         if f in selection.selected + selection.approved_dependencies)
    active = bool(dependencies)
    issues, invalid = [], set()

    def add(code, source, field_name=None, resolution_only=False):
        source_id = source.item_id if isinstance(source, InventoryItem) else source.table_id
        issues.append(ScheduleIssue(code, source_id, source.node.span, field_name, resolution_only))
        if not resolution_only:
            invalid.add(source_id)

    ambiguous_scope, ambiguous_tables = False, set()
    if active:
        for node, code in _scope_mutations(parsed, selected_scope):
            issues.append(ScheduleIssue(code, _identity(parsed, node, ()), node.span))
            ambiguous_scope = True
    for table in tables:
        if not active or not _is_schedule(table.path):
            continue
        if table.effective_scope.kind == 'unresolved':
            add('unresolved_scope', table)
        elif table.effective_scope == selected_scope and table.fields:
            add('ambiguous_table_semantics', table)
            ambiguous_tables.add((table.effective_scope, table.path))
    assessed, candidates, members, index = [], {}, {}, defaultdict(list)
    references = 0
    for item in items:
        table = tables_by_id[item.table_id]
        schedule = _is_schedule(table.path)
        if not schedule or not active or item.effective_scope != selected_scope:
            disposition = 'pending'
            if schedule:
                disposition = 'not_selected' if not active else (
                    'unresolved_scope' if item.effective_scope.kind == 'unresolved' else 'out_of_scope')
            assessed.append(replace(item, disposition=disposition))
            continue
        if len(table.path) != 3 or table.path[-1] not in _KINDS:
            add('unsupported_schedule_table', item)
            assessed.append(replace(item, disposition='blocked'))
            continue
        kind = table.path[-1]
        index[(item.effective_scope, item.key)].append(item)
        if ambiguous_scope:
            add('ambiguous_scope_semantics', item)
        if (table.effective_scope, table.path) in ambiguous_tables:
            add('ambiguous_table_semantics', item)
        allowed = {'member'} if kind == 'group' else {'start', 'end'} | ({'day'} if kind == 'recurring' else set())
        values, accounting = {}, []
        for f in item.fields:
            node = f.node
            if node.kind != 'statement' or len(node.tokens) < 3 or node.tokens[0] != 'set':
                add('ambiguous_field_semantics', item, f.name)
                accounting.append(replace(f, disposition='blocked'))
                continue
            if f.name in values:
                add('duplicate_field', item, f.name)
                accounting.append(replace(f, disposition='blocked'))
                continue
            values[f.name] = node.tokens[2:]
            if f.name in {'comment', 'uuid', 'color'}:
                accounting.append(replace(f, disposition='retained_metadata'))
            elif f.name in allowed:
                accounting.append(replace(f, disposition='normalized'))
            else:
                add('unsupported_field', item, f.name)
                accounting.append(replace(f, disposition='blocked'))
        if kind == 'group':
            names = values.get('member', ())
            references += len(names)
            if references > MAX_REFERENCES:
                raise NormalizationError('assessment_limit')
            if not names:
                add('missing_member', item)
            if len(set(names)) != len(names):
                add('duplicate_member', item)
            if answers[4].get(item.item_id) != 'symbolic_union':
                add('unknown_group_membership_semantics', item)
            context = answers[0].get(item.item_id)
            if context is None:
                add('unknown_status', item, 'status')
            accounting.append(FieldAccounting('status', None, 'normalized' if context else 'blocked',
                                              'operator' if context else 'unknown'))
            members[item.item_id] = names
            candidates[item.item_id] = ScheduleResource(item.item_id, item.key, kind, context.enabled if context else False)
        else:
            resource = _literal_resource(item, kind, values, answers, accounting, add)
            if resource is not None:
                candidates[item.item_id] = resource
        assessed.append(replace(item, fields=tuple(accounting)))
    for matches in index.values():
        if len(matches) > 1:
            for item in matches:
                add('duplicate_name', item)
    _resolve_groups(candidates, members, index, by_id, add, invalid)
    unresolved = {issue.source_id for issue in issues if issue.resolution_only}
    assessed = [replace(item, disposition='blocked', fields=tuple(
                    replace(f, disposition='blocked') if f.disposition == 'normalized' else f
                    for f in item.fields)) if item.item_id in invalid else
                replace(item, disposition='assessed_unresolved' if item.item_id in unresolved else 'normalized')
                if item.item_id in candidates else item for item in assessed]
    resources = tuple(candidates[item.item_id] for item in items if item.item_id in candidates and item.item_id not in invalid)
    return ScheduleAssessment(parsed, selected_scope, selection, dependencies, decisions, tuple(tables), tuple(assessed),
                              resources, tuple(issues), bool(issues))
