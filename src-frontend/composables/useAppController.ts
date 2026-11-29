import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
	invokeTauri,
	isTauriRuntime,
	listenForStatusChanges,
	listenForSystemProxyFailures,
	listenForTunFailures,
	type TauriCommandArgs,
	type TauriCommandName,
	type TauriCommandResult,
} from '../services/tauri';
import { useCatalog } from './useCatalog';
import { useAccountActions } from './useAccountActions';
import { createStatusRefreshScheduler } from './statusRefresh';
import type {
	AppNotifier,
	AppSettings,
	AppStatus,
	SettingDefinition,
	SettingValue,
} from '../types';

export type { AppNoticeKind, AppNotifier } from '../types';

const previewStatus: AppStatus = {
	connection: 'disconnected',
	account_service: 'unknown',
	is_bound: false,
	control_bound: false,
	acceleration: { phase: 'idle', game: null, zone: null },
	router: { mac: 'Not configured', model: 'Not configured', type: 'Not configured' },
	account: null,
	avatar: null,
	message: null,
};

type Operation = 'idle' | 'starting' | 'stopping';
const ACCELERATION_OPERATION_TIMEOUT_MS = 5_000;
const STATUS_REFRESH_DEBOUNCE_MS = 50;

export function useAppController(notify: AppNotifier) {
	const inTauri = isTauriRuntime();
	const status = ref<AppStatus>(previewStatus);
	const settings = ref<AppSettings>({});
	const settingDefinitions = ref<SettingDefinition[]>([]);
	const unbindDialogOpen = ref(false);
	const settingsSaving = ref(false);
	const busy = ref(inTauri);
	const loginBusy = ref(false);
	const operation = ref<Operation>('idle');
	let accelerationTimer: number | undefined;
	let statusListener: Promise<() => void> | undefined;
	let tunFailureListener: Promise<() => void> | undefined;
	let systemProxyFailureListener: Promise<() => void> | undefined;

	async function command<K extends TauriCommandName>(
		name: K,
		...args: TauriCommandArgs<K>
	): Promise<TauriCommandResult<K>> {
		if (inTauri) return invokeTauri(name, ...args);
		if (name === 'get_status') return status.value as TauriCommandResult<K>;
		if (name === 'get_app_setting_definitions') {
			return settingDefinitions.value as TauriCommandResult<K>;
		}
		const commandArgs = args[0] as { key?: string; value?: SettingValue } | undefined;
		if (name === 'get_app_setting') {
			return settings.value[String(commandArgs?.key)] as TauriCommandResult<K>;
		}
		if (name === 'update_app_setting') {
			const key = String(commandArgs?.key);
			const value = commandArgs?.value as SettingValue;
			settings.value = { ...settings.value, [key]: value };
			return value as TauriCommandResult<K>;
		}
		throw new Error('This action is unavailable in browser preview');
	}

	const catalog = useCatalog(command, status, inTauri);
	const { catalog: gameCatalog, gameId, zoneSelection, zones, clearCatalog, loadCatalog } = catalog;

	function clearAccelerationTimer(): void {
		if (accelerationTimer === undefined) return;
		window.clearTimeout(accelerationTimer);
		accelerationTimer = undefined;
	}

	function settleAccelerationOperation(operationName: Exclude<Operation, 'idle'>): void {
		const completed =
			(operationName === 'starting' && status.value.acceleration.phase !== 'idle') ||
			(operationName === 'stopping' && status.value.acceleration.phase === 'idle');
		if (completed) {
			operation.value = 'idle';
			return;
		}

		accelerationTimer = window.setTimeout(() => {
			if (operation.value === operationName) operation.value = 'idle';
			accelerationTimer = undefined;
		}, ACCELERATION_OPERATION_TIMEOUT_MS);
	}

	async function readStatus(showMessage = false, reportError = true): Promise<boolean> {
		try {
			status.value = await command('get_status');
			if (!status.value.is_bound) clearCatalog();
			if (showMessage && status.value.message) notify('info', status.value.message);
			return true;
		} catch (error) {
			if (reportError) notify('error', String(error));
			return false;
		}
	}

	async function reloadCatalog(reportError = true): Promise<boolean> {
		try {
			await loadCatalog();
			return true;
		} catch (error) {
			if (reportError) notify('error', String(error));
			return false;
		}
	}

	const accountActions = useAccountActions({
		inTauri,
		command,
		status,
		busy,
		loginBusy,
		unbindDialogOpen,
		notify,
		clearCatalog,
		readStatus,
		reloadCatalog,
	});

	async function saveSetting(key: string, value: SettingValue): Promise<boolean> {
		if (settingsSaving.value) return false;
		settingsSaving.value = true;
		try {
			const savedValue = await command('update_app_setting', {
				key,
				value,
			});
			settings.value = { ...settings.value, [key]: savedValue };
			return true;
		} catch (error) {
			notify('error', String(error));
			try {
				const currentValue = await command('get_app_setting', { key });
				settings.value = { ...settings.value, [key]: currentValue };
			} catch {
				// Keep the displayed value if the individual setting cannot be reloaded.
			}
			return false;
		} finally {
			settingsSaving.value = false;
		}
	}

	async function reconnect(): Promise<void> {
		if (busy.value || status.value.connection === 'reconnecting') return;
		busy.value = true;
		try {
			status.value = await command('reconnect');
			notify('success', 'Connection restored');
		} catch (error) {
			clearAccelerationTimer();
			operation.value = 'idle';
			notify('error', String(error));
			await readStatus(false, false);
		} finally {
			busy.value = false;
		}
	}

	async function stopAcceleration(): Promise<void> {
		if (busy.value || status.value.acceleration.phase !== 'active') return;
		busy.value = true;
		operation.value = 'stopping';
		clearAccelerationTimer();
		try {
			status.value = await command('stop_acceleration');
			settleAccelerationOperation('stopping');
		} catch (error) {
			notify('error', String(error));
			await readStatus(false, false);
			operation.value = 'idle';
		} finally {
			busy.value = false;
		}
	}

	async function startAcceleration(): Promise<void> {
		if (busy.value || operation.value !== 'idle' || !gameId.value || !zoneSelection.value.zoneId) {
			return;
		}

		operation.value = 'starting';
		clearAccelerationTimer();

		try {
			status.value = await command('start_acceleration', {
				gameId: gameId.value,
				zoneId: zoneSelection.value.zoneId,
				serverId: zoneSelection.value.serverId,
			});
			settleAccelerationOperation('starting');
		} catch (error) {
			notify('error', String(error));
			await readStatus(false, false);
			operation.value = 'idle';
		}
	}

	const accelerationStatus = computed(() => {
		if (operation.value === 'stopping') return { text: 'Stopping', type: 'warning' as const };
		if (status.value.acceleration.phase === 'starting')
			return { text: 'Starting', type: 'warning' as const };
		if (status.value.acceleration.phase === 'active')
			return { text: 'Active', type: 'success' as const };
		if (operation.value === 'starting') return { text: 'Connecting', type: 'warning' as const };
		return { text: 'Inactive', type: 'default' as const };
	});

	async function refreshStatusFromEvent(): Promise<void> {
		const wasAvailable = status.value.account_service === 'available';
		const wasStarting = status.value.acceleration.phase === 'starting';
		if (!(await readStatus(false, false))) return;
		if (
			operation.value === 'starting' &&
			(status.value.acceleration.phase !== 'idle' || wasStarting)
		) {
			clearAccelerationTimer();
			operation.value = 'idle';
		} else if (operation.value === 'stopping' && status.value.acceleration.phase === 'idle') {
			clearAccelerationTimer();
			operation.value = 'idle';
		}
		if (status.value.account_service === 'available' && (!wasAvailable || !gameCatalog.value)) {
			await reloadCatalog(false);
		}
	}

	const statusRefresh = createStatusRefreshScheduler(
		() => busy.value,
		refreshStatusFromEvent,
		STATUS_REFRESH_DEBOUNCE_MS,
	);

	function scheduleStatusRefresh(): void {
		statusRefresh.schedule();
	}

	watch(busy, (isBusy) => {
		if (!isBusy) statusRefresh.flushPending();
	});

	async function initialize(): Promise<void> {
		if (!inTauri) {
			busy.value = false;
			return;
		}
		try {
			status.value = await command('get_status');
			try {
				settingDefinitions.value = await command(
					'get_app_setting_definitions',
				);
			} catch {
				settingDefinitions.value = [];
			}
			const settingValues = await Promise.all(
				settingDefinitions.value.map(async (definition) => {
					try {
						return [
							definition.key,
							await command('get_app_setting', { key: definition.key }),
						] as const;
					} catch {
						return [definition.key, definition.default] as const;
					}
				}),
			);
			settings.value = Object.fromEntries(settingValues);
			await reloadCatalog(false);
		} catch {
			await readStatus(false, false);
		} finally {
			busy.value = false;
		}
		if (!gameCatalog.value && status.value.is_bound) {
			void accountActions.refreshSessionAndCatalog();
		}
	}

	onMounted(() => {
		void initialize();
		if (inTauri) {
			statusListener = listenForStatusChanges(scheduleStatusRefresh);
			tunFailureListener = listenForTunFailures((message) => {
				notify('error', message);
			});
			systemProxyFailureListener = listenForSystemProxyFailures((message) => {
				notify('error', message);
			});
		}
	});

	onUnmounted(() => {
		clearAccelerationTimer();
		statusRefresh.dispose();
		if (statusListener) void statusListener.then((unlisten) => unlisten());
		if (tunFailureListener) void tunFailureListener.then((unlisten) => unlisten());
		if (systemProxyFailureListener) void systemProxyFailureListener.then((unlisten) => unlisten());
	});

	return {
		status,
		settings,
		settingDefinitions,
		busy,
		operation,
		gameCatalog,
		gameId,
		zoneSelection,
		zones,
		accelerationStatus,
		settingsSaving,
		...accountActions,
		saveSetting,
		reconnect,
		startAcceleration,
		stopAcceleration,
	};
}
