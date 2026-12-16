import type { Ref } from 'vue';
import type { AppNotifier, AppStatus } from '../types';
import type { TauriCommand } from '../services/tauri';

type Command = TauriCommand;

type AccountActionsOptions = {
	inTauri: boolean;
	command: Command;
	status: Ref<AppStatus>;
	busy: Ref<boolean>;
	loginBusy: Ref<boolean>;
	unbindDialogOpen: Ref<boolean>;
	showToast: AppNotifier;
	clearCatalog: () => void;
	readStatus: () => Promise<boolean>;
	reloadCatalog: () => Promise<boolean>;
};

export function useAccountActions({
	inTauri,
	command,
	status,
	busy,
	loginBusy,
	unbindDialogOpen,
	showToast,
	clearCatalog,
	readStatus,
	reloadCatalog,
}: AccountActionsOptions) {
	async function refreshAccountSession(): Promise<void> {
		if (!inTauri || busy.value) return;
		busy.value = true;
		try {
			status.value = await command('check_account_session');
			if (!(await reloadCatalog())) {
				showToast('warning', 'Account refreshed, but the game catalog could not be loaded');
				return;
			}
		} catch (error) {
			showToast('error', `Account refresh failed: ${String(error)}`);
			await readStatus();
		} finally {
			busy.value = false;
		}
	}

	async function exitAccount(): Promise<void> {
		busy.value = true;
		try {
			status.value = await command('unbind');
			clearCatalog();
			unbindDialogOpen.value = false;
			showToast('success', 'Logged out');
		} catch (error) {
			showToast('error', `Failed to log out: ${String(error)}`);
			await readStatus();
		} finally {
			busy.value = false;
		}
	}

	async function requestCode(phone: string): Promise<boolean> {
		busy.value = true;
		try {
			await command('request_verification_code', { phone, country: '86' });
			showToast('success', 'Verification code sent');
			return true;
		} catch (error) {
			showToast('error', `Failed to request verification code: ${String(error)}`);
			await readStatus();
			return false;
		} finally {
			busy.value = false;
		}
	}

	async function login(phone: string, code: string): Promise<boolean> {
		busy.value = true;
		loginBusy.value = true;
		try {
			status.value = await command('login_and_bind', {
				phone,
				country: '86',
				code,
			});
			if (!(await reloadCatalog())) {
				showToast('warning', 'Logged in, but the game catalog could not be loaded');
			}
			return true;
		} catch (error) {
			showToast('error', `Login failed: ${String(error)}`);
			await readStatus();
			return false;
		} finally {
			loginBusy.value = false;
			busy.value = false;
		}
	}

	async function refreshSessionAndCatalog(): Promise<void> {
		try {
			status.value = await command('check_account_session');
			await reloadCatalog();
		} catch {
			await readStatus();
		}
	}

	return {
		refreshAccountSession,
		exitAccount,
		requestCode,
		login,
		refreshSessionAndCatalog,
	};
}
