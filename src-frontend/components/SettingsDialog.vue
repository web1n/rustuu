<script setup lang="ts">
import { computed, reactive, watch } from 'vue';
import type { AppSettings, SettingDefinition, SettingValue } from '../types';

const props = defineProps<{
	settings: AppSettings;
	definitions: SettingDefinition[];
	saving: boolean;
	save: (key: string, value: SettingValue) => Promise<boolean>;
}>();

const show = defineModel<boolean>('open', { required: true });
const numberInputs = reactive<Record<string, number | null>>({});
const textInputs = reactive<Record<string, string>>({});

const settingGroups = computed(() => {
	const groups = new Map<string, SettingDefinition[]>();
	for (const definition of props.definitions) {
		const settings = groups.get(definition.group) ?? [];
		settings.push(definition);
		groups.set(definition.group, settings);
	}
	return Array.from(groups, ([label, settings]) => ({ label, settings }));
});

function readSetting(definition: SettingDefinition): SettingValue {
	return props.settings[definition.key] ?? definition.default;
}

function syncInputs(): void {
	for (const definition of props.definitions) {
		if (definition.setting_type.kind === 'number') {
			numberInputs[definition.key] = Number(readSetting(definition));
		} else if (definition.setting_type.kind === 'text') {
			textInputs[definition.key] = String(readSetting(definition));
		}
	}
}

watch([show, () => props.settings, () => props.definitions], ([isOpen]) => {
	if (isOpen && !props.saving) syncInputs();
});

async function saveSetting(key: string, value: SettingValue): Promise<void> {
	if (props.saving) return;
	if (!(await props.save(key, value))) syncInputs();
}

function updateNumber(key: string, value: number | null): void {
	numberInputs[key] = value;
}

function updateText(key: string, value: string): void {
	textInputs[key] = value;
}

async function saveNumber(definition: SettingDefinition): Promise<void> {
	if (definition.setting_type.kind !== 'number') return;
	const value = numberInputs[definition.key];
	const { min, max } = definition.setting_type;
	if (
		value === null ||
		value === undefined ||
		!Number.isInteger(value) ||
		value < min ||
		value > max
	) {
		numberInputs[definition.key] = Number(readSetting(definition));
		return;
	}
	if (value !== readSetting(definition)) await saveSetting(definition.key, value);
}

async function saveText(definition: SettingDefinition): Promise<void> {
	if (definition.setting_type.kind !== 'text') return;
	const value = textInputs[definition.key];
	if (value !== readSetting(definition)) await saveSetting(definition.key, value);
}
</script>

<template>
	<n-modal v-model:show="show" :mask-closable="false" :close-on-esc="!saving">
		<n-card
			class="w-[calc(100vw-2rem)] max-w-lg select-none"
			title="Settings"
			size="small"
			:closable="!saving"
			@close="show = false"
		>
			<n-alert type="info" :bordered="false" class="mb-4">
				Restart RustUU after changing settings for them to take effect.
			</n-alert>
			<section v-for="group in settingGroups" :key="group.label">
				<h3 class="mb-3 mt-0 text-sm font-semibold text-gray-500 dark:text-gray-400">
					{{ group.label }}
				</h3>
				<div class="space-y-4">
					<div
						v-for="definition in group.settings"
						:key="definition.key"
						class="flex items-center justify-between gap-4"
					>
						<div class="min-w-0 flex-1">
							<p class="m-0 text-sm font-medium">{{ definition.label }}</p>
						</div>
						<n-switch
							v-if="definition.setting_type.kind === 'boolean'"
							:value="readSetting(definition) as boolean"
							class="shrink-0"
							:disabled="saving"
							@update:value="saveSetting(definition.key, $event)"
						/>
						<n-input-number
							v-else-if="definition.setting_type.kind === 'number'"
							:value="numberInputs[definition.key]"
							:min="definition.setting_type.min"
							:max="definition.setting_type.max"
							:precision="0"
							:step="1"
							:show-button="false"
							class="w-28! shrink-0"
							:disabled="saving"
							@update:value="updateNumber(definition.key, $event)"
							@blur="saveNumber(definition)"
						/>
						<n-input
							v-else-if="definition.setting_type.kind === 'text'"
							:value="textInputs[definition.key]"
							class="w-28! shrink-0"
							:disabled="saving"
							@update:value="updateText(definition.key, $event)"
							@blur="saveText(definition)"
						/>
					</div>
				</div>
			</section>

			<template #footer>
				<div class="flex justify-end gap-2">
					<n-button :disabled="saving" @click="show = false">Cancel</n-button>
					<n-button type="primary" :disabled="saving" @click="show = false">OK</n-button>
				</div>
			</template>
		</n-card>
	</n-modal>
</template>
