<script setup lang="ts">
import { onUnmounted, reactive, ref, watch } from 'vue';
import type { FormInst, FormItemRule, FormRules } from 'naive-ui';

const props = defineProps<{
	busy: boolean;
	loginBusy: boolean;
	requestCode: (phone: string) => Promise<boolean>;
	submit: (phone: string, code: string) => Promise<boolean>;
}>();

const show = defineModel<boolean>('open', { required: true });
const formRef = ref<FormInst | null>(null);
const formValue = reactive({ phone: '', code: '' });
const codeRequested = ref(false);
const codeCooldown = ref(0);
const requestingCode = ref(false);

function validatePhone(_rule: FormItemRule, value: string): boolean | Error {
	return /^\d{11}$/.test(value.trim()) || new Error('Enter an 11-digit phone number');
}

function validateCode(_rule: FormItemRule, value: string): boolean | Error {
	return /^\d{6}$/.test(value.trim()) || new Error('Enter a 6-digit verification code');
}

const rules: FormRules = {
	phone: [{ validator: validatePhone, trigger: ['input', 'blur'] }],
	code: [{ validator: validateCode, trigger: ['input', 'blur'] }],
};

let cooldownTimer: number | undefined;

function clearCooldownTimer(): void {
	if (cooldownTimer !== undefined) {
		window.clearInterval(cooldownTimer);
		cooldownTimer = undefined;
	}
}

function startCodeCooldown(): void {
	codeRequested.value = true;
	codeCooldown.value = 60;
	clearCooldownTimer();
	cooldownTimer = window.setInterval(() => {
		codeCooldown.value -= 1;
		if (codeCooldown.value <= 0) {
			codeCooldown.value = 0;
			clearCooldownTimer();
		}
	}, 1000);
}

function allowDigits(value: string): boolean {
	return /^\d*$/.test(value);
}

async function validateForm(paths?: string[]): Promise<boolean> {
	if (!formRef.value) return false;
	try {
		await formRef.value.validate(undefined, paths);
		return true;
	} catch {
		return false;
	}
}

function resetForm(): void {
	formValue.phone = '';
	formValue.code = '';
	formRef.value?.restoreValidation();
}

async function requestLoginCode(): Promise<void> {
	if (props.busy || requestingCode.value || codeCooldown.value > 0) return;
	requestingCode.value = true;
	try {
		if (!(await validateForm(['phone']))) return;
		if (await props.requestCode(formValue.phone.trim())) startCodeCooldown();
	} finally {
		requestingCode.value = false;
	}
}

async function submitLogin(): Promise<void> {
	if (props.busy || requestingCode.value || !(await validateForm())) return;
	if (await props.submit(formValue.phone.trim(), formValue.code.trim())) show.value = false;
}

watch(
	() => show.value,
	(isOpen) => {
		if (!isOpen) resetForm();
	},
);

onUnmounted(clearCooldownTimer);
</script>

<template>
	<n-modal v-model:show="show" :mask-closable="false" :close-on-esc="!busy && !requestingCode">
		<n-card class="w-[calc(100vw-2rem)] max-w-md select-none" title="Log In" size="small">
			<n-form
				ref="formRef"
				:model="formValue"
				:rules="rules"
				:disabled="busy || requestingCode"
				@submit.prevent="submitLogin"
			>
				<n-form-item label="Phone number" path="phone">
					<n-input
						v-model:value="formValue.phone"
						:allow-input="allowDigits"
						:maxlength="11"
						:input-props="{
							class: 'select-text',
							type: 'tel',
							inputmode: 'numeric',
							autocomplete: 'tel',
						}"
						placeholder="11-digit phone number"
					/>
				</n-form-item>
				<n-form-item label="Verification code" path="code">
					<div class="flex w-full items-start gap-2">
						<n-input
							class="min-w-0 flex-1"
							v-model:value="formValue.code"
							:allow-input="allowDigits"
							:maxlength="6"
							:input-props="{
								class: 'select-text',
								inputmode: 'numeric',
								autocomplete: 'one-time-code',
							}"
						/>
						<n-button
							class="shrink-0 whitespace-nowrap"
							type="primary"
							secondary
							attr-type="button"
							:disabled="busy || requestingCode || codeCooldown > 0"
							:loading="requestingCode"
							@click="requestLoginCode"
						>
							{{
								codeCooldown > 0
									? `Retry in ${codeCooldown}s`
									: codeRequested
										? 'Resend code'
										: 'Send code'
							}}
						</n-button>
					</div>
				</n-form-item>
				<div class="mt-2 flex justify-end gap-2">
					<n-button attr-type="button" :disabled="busy || requestingCode" @click="show = false">
						Cancel
					</n-button>
					<n-button
						attr-type="submit"
						type="primary"
						:disabled="busy || requestingCode"
						:loading="loginBusy"
					>
						Log In
					</n-button>
				</div>
			</n-form>
		</n-card>
	</n-modal>
</template>
