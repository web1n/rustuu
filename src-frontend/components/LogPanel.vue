<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue';
import { invokeTauri, isTauriRuntime, listenForLogBatches } from '../services/tauri';
import type { LogRecord } from '../types';

const props = defineProps<{ show: boolean }>();
const emit = defineEmits<{ 'update:show': [show: boolean] }>();

const records = ref<LogRecord[]>([]);
const loadError = ref(false);
const orderedRecords = computed(() => [...records.value].reverse());
let unlisten: (() => void) | undefined;
let disposed = false;
let connecting = false;
let connected = false;

function merge(incoming: LogRecord[]): void {
	const byId = new Map(records.value.map((record) => [record.id, record]));
	for (const record of incoming) byId.set(record.id, record);
	records.value = [...byId.values()]
		.sort(
			(left, right) => left.timestamp_ms - right.timestamp_ms || left.id.localeCompare(right.id),
		)
		.slice(-200);
}

function formatTime(timestamp: number): string {
	return new Intl.DateTimeFormat(undefined, {
		month: '2-digit',
		day: '2-digit',
		hour: '2-digit',
		minute: '2-digit',
		second: '2-digit',
	}).format(new Date(timestamp));
}

function levelClass(level: LogRecord['level']): string {
	if (level === 'error') return 'text-red-600 dark:text-red-400';
	if (level === 'warn') return 'text-amber-600 dark:text-amber-400';
	if (level === 'debug' || level === 'trace') return 'text-slate-500 dark:text-slate-400';
	return 'text-blue-600 dark:text-blue-400';
}

async function connect(): Promise<void> {
	if (!isTauriRuntime() || connecting || connected) return;
	connecting = true;
	loadError.value = false;
	try {
		const stop = await listenForLogBatches(merge);
		if (disposed) {
			stop();
			return;
		}
		unlisten = stop;
		merge(await invokeTauri('get_recent_logs', { limit: 200 }));
		connected = true;
	} catch {
		unlisten?.();
		unlisten = undefined;
		loadError.value = true;
	} finally {
		connecting = false;
	}
}

watch(
	() => props.show,
	(show) => {
		if (show) void connect();
	},
);

onUnmounted(() => {
	disposed = true;
	unlisten?.();
});
</script>

<template>
	<n-modal :show="show" :mask-closable="false" @update:show="emit('update:show', $event)">
		<n-card
			class="w-[calc(100vw-2rem)] max-w-lg select-none"
			title="Recent logs"
			size="small"
			closable
			@close="emit('update:show', false)"
		>
			<p v-if="loadError" class="text-sm text-red-600">Could not load recent logs.</p>
			<n-empty v-else-if="records.length === 0" description="No recent logs" />
			<n-virtual-list
				v-else
				style="max-height: 70vh"
				:item-size="96"
				:items="orderedRecords"
				item-resizable
				key-field="id"
			>
				<template #default="{ item: record }">
					<div class="pb-2">
						<article
							class="rounded-lg border border-slate-200/80 bg-white/70 p-3 dark:border-slate-700 dark:bg-slate-900/60"
						>
							<div class="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
								<time class="font-mono text-slate-500 dark:text-slate-400">
									{{ formatTime(record.timestamp_ms) }}
								</time>
								<span class="font-semibold uppercase" :class="levelClass(record.level)">
									{{ record.level }}
								</span>
								<span
									class="rounded bg-slate-100 px-1.5 py-0.5 text-slate-600 dark:bg-slate-800 dark:text-slate-300"
								>
									{{ record.source }}
								</span>
								<span class="min-w-0 break-all text-slate-500 dark:text-slate-400">
									{{ record.target }}
								</span>
							</div>
							<p
								class="mb-0 mt-2 whitespace-pre-wrap break-words text-sm text-slate-800 dark:text-slate-100"
							>
								{{ record.message }}
							</p>
							<div
								v-if="record.fields && Object.keys(record.fields).length > 0"
								class="mt-3 border-t border-slate-200/80 pt-2 text-sm dark:border-slate-700"
							>
								<dl class="mb-0 space-y-1">
									<div
										v-for="[name, value] in Object.entries(record.fields)"
										:key="name"
										class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4"
									>
										<dt class="font-mono text-slate-500 dark:text-slate-400">{{ name }}</dt>
										<dd class="m-0 break-all text-slate-700 dark:text-slate-200">
											{{ value }}
										</dd>
									</div>
								</dl>
							</div>
						</article>
					</div>
				</template>
			</n-virtual-list>
		</n-card>
	</n-modal>
</template>
