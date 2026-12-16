<script setup lang="ts">
import { defineAsyncComponent, ref } from 'vue';
import AccelerationPanel from './components/AccelerationPanel.vue';
import GameBackground from './components/GameBackground.vue';
import HeaderBar from './components/HeaderBar.vue';
import ProxyBar from './components/ProxyBar.vue';
import type { NotificationType } from 'naive-ui';
import { useAppController, type AppNotifier } from './composables/useAppController';

const LoginDialog = defineAsyncComponent(() => import('./components/LoginDialog.vue'));
const LogoutDialog = defineAsyncComponent(() => import('./components/LogoutDialog.vue'));
const SettingsDialog = defineAsyncComponent(() => import('./components/SettingsDialog.vue'));
const AboutDialog = defineAsyncComponent(() => import('./components/AboutDialog.vue'));
const LogPanel = defineAsyncComponent(() => import('./components/LogPanel.vue'));
const logsOpen = ref(false);

const notification = useNotification();

const showToast: AppNotifier = (kind, text) => {
	notification[kind as NotificationType]({
		content: text,
		duration: 5000,
		closable: true,
		keepAliveOnHover: true,
	});
};

const {
	status,
	settings,
	settingDefinitions,
	busy,
	loginBusy,
	operation,
	gameCatalog,
	gameId,
	zoneSelection,
	zones,
	accelerationStatus,
	bindDialogOpen,
	unbindDialogOpen,
	settingsDialogOpen,
	aboutDialogOpen,
	settingsSaving,
	refreshAccountSession,
	reconnect,
	startAcceleration,
	stopAcceleration,
	exitAccount,
	saveSetting,
	requestCode,
	login,
} = useAppController(showToast);
</script>

<template>
	<div
		class="relative isolate min-h-dvh select-none overflow-hidden"
		@contextmenu.prevent
		@dragstart.prevent
	>
		<GameBackground />

		<div class="relative z-10 flex min-h-dvh flex-col">
			<HeaderBar
				:status="status"
				:busy="busy"
				@bind="bindDialogOpen = true"
				@refresh="refreshAccountSession"
				@reconnect="reconnect"
				@logout="unbindDialogOpen = true"
				@settings="settingsDialogOpen = true"
				@about="aboutDialogOpen = true"
			/>
			<AccelerationPanel
				v-model:game-id="gameId"
				v-model:zone-selection="zoneSelection"
				:status="status"
				:busy="busy"
				:operation="operation"
				:games="gameCatalog?.games || []"
				:zones="zones"
				:acceleration-status="accelerationStatus"
				@start="startAcceleration"
				@stop="stopAcceleration"
			/>
			<ProxyBar @settings="settingsDialogOpen = true" @logs="logsOpen = true" />
		</div>

		<LoginDialog
			v-model:open="bindDialogOpen"
			:busy="busy"
			:login-busy="loginBusy"
			:request-code="requestCode"
			:submit="login"
		/>
		<LogoutDialog v-model:open="unbindDialogOpen" :busy="busy" @confirm="exitAccount" />
		<AboutDialog v-model:open="aboutDialogOpen" />
		<LogPanel :show="logsOpen" @update:show="logsOpen = $event" />
		<SettingsDialog
			v-model:open="settingsDialogOpen"
			:settings="settings"
			:definitions="settingDefinitions"
			:saving="settingsSaving"
			:save="saveSetting"
		/>
	</div>
</template>
