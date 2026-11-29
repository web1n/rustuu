<script setup lang="ts">
import { defineAsyncComponent } from 'vue';
import AccelerationPanel from './components/AccelerationPanel.vue';
import GameBackground from './components/GameBackground.vue';
import ProxyBar from './components/ProxyBar.vue';
import type { NotificationType } from 'naive-ui';
import { useAppController, type AppNotifier } from './composables/useAppController';
const SettingsDialog = defineAsyncComponent(() => import('./components/SettingsDialog.vue'));
const AboutDialog = defineAsyncComponent(() => import('./components/AboutDialog.vue'));

const notification = useNotification();
const notify: AppNotifier = (kind, text) => {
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
	operation,
	gameCatalog,
	gameId,
	zoneSelection,
	zones,
	accelerationStatus,
	settingsDialogOpen,
	aboutDialogOpen,
	settingsSaving,
	startAcceleration,
	stopAcceleration,
	saveSetting,
} = useAppController(notify);
</script>

<template>
	<div
		class="relative isolate min-h-dvh select-none overflow-hidden"
		@contextmenu.prevent
		@dragstart.prevent
	>
		<GameBackground />

		<div class="relative z-10 flex min-h-dvh flex-col">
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
			<ProxyBar @settings="settingsDialogOpen = true" />
		</div>

		<AboutDialog v-model:open="aboutDialogOpen" />
		<SettingsDialog
			v-model:open="settingsDialogOpen"
			:settings="settings"
			:definitions="settingDefinitions"
			:saving="settingsSaving"
			:save="saveSetting"
		/>
	</div>
</template>
