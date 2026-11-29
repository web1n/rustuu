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
	notify: AppNotifier;
	clearCatalog: () => void;
	readStatus: (showMessage?: boolean, reportError?: boolean) => Promise<boolean>;
	reloadCatalog: (reportError?: boolean) => Promise<boolean>;
};

export function useAccountActions({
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
}: AccountActionsOptions) {
	async function refreshAccountSession(): Promise<void> {
		if (!inTauri || busy.value) return;
		busy.value = true;
		try {
			status.value = await command('check_account_session');
			if (!(await reloadCatalog(false))) {
				notify('warning', 'Account refreshed, but the game catalog could not be loaded');
				return;
			}
			notify('success', 'Account refreshed');
		} catch (error) {
			notify('error', String(error));
			await readStatus(false, false);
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
			notify('success', 'Logged out');
		} catch (error) {
			notify('error', String(error));
			await readStatus(false, false);
		} finally {
			busy.value = false;
		}
	}

	async function requestCode(phone: string): Promise<boolean> {
		busy.value = true;
		try {
			await command('request_verification_code', { phone, country: '86' });
			notify('success', 'Verification code sent');
			return true;
		} catch (error) {
			notify('error', String(error));
			await readStatus(false, false);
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
			if (!(await reloadCatalog(false))) {
				notify('warning', 'Logged in, but the game catalog could not be loaded');
			}
			return true;
		} catch (error) {
			notify('error', String(error));
			await readStatus(false, false);
			return false;
		} finally {
			loginBusy.value = false;
			busy.value = false;
		}
	}

	async function refreshSessionAndCatalog(): Promise<void> {
		try {
			status.value = await command('check_account_session');
			await reloadCatalog(false);
		} catch {
			await readStatus(false, false);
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
