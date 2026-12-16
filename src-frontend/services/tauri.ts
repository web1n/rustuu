import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { AppStatus, CatalogResponse, LogRecord, SettingDefinition, SettingValue } from '../types';

type CommandMap = {
	get_recent_logs: { args: { limit?: number }; result: LogRecord[] };
	get_status: { args: undefined; result: AppStatus };
	check_account_session: { args: undefined; result: AppStatus };
	reconnect: { args: undefined; result: AppStatus };
	request_verification_code: {
		args: { phone: string; country: string };
		result: void;
	};
	login_and_bind: {
		args: { phone: string; country: string; code: string };
		result: AppStatus;
	};
	unbind: { args: undefined; result: AppStatus };
	get_game_catalog: { args: undefined; result: CatalogResponse };
	stop_acceleration: { args: undefined; result: AppStatus };
	start_acceleration: {
		args: { gameId: string; zoneId: string; serverId: string | null };
		result: AppStatus;
	};
	get_app_setting_definitions: { args: undefined; result: SettingDefinition[] };
	get_app_setting: { args: { key: string }; result: SettingValue };
	update_app_setting: { args: { key: string; value: SettingValue }; result: SettingValue };
	consume_settings_open_request: { args: undefined; result: boolean };
	consume_about_open_request: { args: undefined; result: boolean };
	get_app_version: { args: undefined; result: string };
};

type CommandArgs<K extends keyof CommandMap> = CommandMap[K]['args'] extends undefined
	? []
	: [args: CommandMap[K]['args']];
type CommandResult<K extends keyof CommandMap> = CommandMap[K]['result'];

export type TauriCommandName = keyof CommandMap;
export type TauriCommandArgs<K extends TauriCommandName> = CommandArgs<K>;
export type TauriCommandResult<K extends TauriCommandName> = CommandResult<K>;

export type TauriCommand = <K extends keyof CommandMap>(
	command: K,
	...args: CommandArgs<K>
) => Promise<CommandResult<K>>;

export function isTauriRuntime(): boolean {
	return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function invokeTauri<K extends keyof CommandMap>(
	command: K,
	...args: CommandArgs<K>
): Promise<CommandResult<K>> {
	if (!isTauriRuntime()) {
		return Promise.reject(new Error('Tauri runtime is not available'));
	}
	return invoke<CommandResult<K>>(command, args[0] as Record<string, unknown> | undefined);
}

export function listenForStatusChanges(handler: () => void): Promise<UnlistenFn> {
	return listen('status-changed', handler);
}

export function listenForLogBatches(handler: (records: LogRecord[]) => void): Promise<UnlistenFn> {
	return listen<LogRecord[]>('logs-appended', (event) => handler(event.payload));
}

export function listenForTunFailures(handler: (message: string) => void): Promise<UnlistenFn> {
	return listen<string>('tun-failed', (event) => handler(event.payload));
}

export function listenForSystemProxyFailures(
	handler: (message: string) => void,
): Promise<UnlistenFn> {
	return listen<string>('system-proxy-failed', (event) => handler(event.payload));
}

export function listenForSettingsRequests(handler: () => void): Promise<UnlistenFn> {
	return listen('settings-requested', handler);
}

export function listenForAboutRequests(handler: () => void): Promise<UnlistenFn> {
	return listen('about-requested', handler);
}
