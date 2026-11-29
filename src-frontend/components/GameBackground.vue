<script setup lang="ts">
import defaultBackground from '../assets/default-background.png';
</script>

<template>
	<div class="pointer-events-none fixed inset-0 z-0" aria-hidden="true">
		<img
			class="h-full w-full object-cover opacity-70"
			:src="defaultBackground"
			draggable="false"
		/>
	</div>
</template>
