import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';

it('requests migration cancellation on actual application exit without changing existing cleanup order or initializing a core', () => {
  const source = readFileSync(`${process.cwd()}/src-tauri/src/lib.rs`, 'utf8');
  const requested = source.slice(source.indexOf('tauri::RunEvent::ExitRequested'), source.indexOf('tauri::RunEvent::Exit =>'));
  const exit = source.slice(source.indexOf('tauri::RunEvent::Exit =>'), source.indexOf('\n            _ => {}', source.indexOf('tauri::RunEvent::Exit =>')));
  const cancellation = 'app_handle.state::<commands::firewall_migration::ManagedState>().shutdown();';
  expect(exit).toContain(cancellation);
  expect(requested).not.toContain('firewall_migration');
  expect(source.split(cancellation)).toHaveLength(2);
  expect(exit.indexOf('attention.set_enabled(false)')).toBeLessThan(exit.indexOf('runtime.shutdown_workspace()'));
  expect(exit.indexOf('runtime.shutdown_workspace()')).toBeLessThan(exit.indexOf(cancellation));
  expect(exit.indexOf(cancellation)).toBeLessThan(exit.indexOf('app_lifecycle::cleanup_before_process_exit(app_handle)'));
  expect(exit).not.toContain('.db.lock()');
  expect(exit).not.toContain('.core(');
  const adapter = readFileSync(`${process.cwd()}/src-tauri/src/commands/firewall_migration.rs`, 'utf8');
  const shutdown = adapter.slice(adapter.indexOf('pub fn shutdown(&self)'), adapter.indexOf('fn authorize('));
  expect(shutdown).toContain('if let Some(core) = self.core.lock().as_ref()');
  expect(shutdown).toContain('core.shutdown()');
  expect(shutdown).not.toContain('self.core(');
});
