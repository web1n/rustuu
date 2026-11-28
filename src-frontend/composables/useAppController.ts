import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
	invokeTauri,
	isTauriRuntime,
	type TauriCommandArgs,
	type TauriCommandName,
	type TauriCommandResult,
} from '../services/tauri';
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


export function useAppController(notify: AppNotifier) {
	const inTauri = isTauriRuntime();
	const status = ref<AppStatus>(previewStatus);
	const busy = ref(inTauri);

	async function command<K extends TauriCommandName>(
		name: K,
		...args: TauriCommandArgs<K>
	): Promise<TauriCommandResult<K>> {
		if (inTauri) return invokeTauri(name, ...args);
		if (name === 'get_status') return status.value as TauriCommandResult<K>;
		throw new Error('This action is unavailable in browser preview');
	}

	async function readStatus(showMessage = false, reportError = true): Promise<boolean> {
		try {
			status.value = await command('get_status');
			if (showMessage && status.value.message) notify('info', status.value.message);
			return true;
		} catch (error) {
			if (reportError) notify('error', String(error));
			return false;
		}
	}

	async function initialize(): Promise<void> {
		if (!inTauri) {
			busy.value = false;
			return;
		}
		try {
			status.value = await command('get_status');
		} catch {
			await readStatus(false, false);
		} finally {
			busy.value = false;
		}
	}

	onMounted(() => {
		void initialize();
	});

	return {
		status,
		busy,
	};
}
