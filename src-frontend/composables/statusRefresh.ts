export function createStatusRefreshScheduler(
	isBusy: () => boolean,
	refresh: () => Promise<void>,
	delayMs: number,
) {
	let timer: ReturnType<typeof setTimeout> | undefined;
	let inFlight = false;
	let pending = false;
	let disposed = false;

	function schedule(): void {
		if (disposed) return;
		if (isBusy() || inFlight) {
			pending = true;
			return;
		}
		if (timer !== undefined) return;

		timer = setTimeout(() => {
			timer = undefined;
			void refreshOnce();
		}, delayMs);
	}

	async function refreshOnce(): Promise<void> {
		if (isBusy() || inFlight) {
			pending = true;
			return;
		}

		pending = false;
		inFlight = true;
		try {
			await refresh();
		} finally {
			inFlight = false;
			if (pending && !isBusy()) schedule();
		}
	}

	function flushPending(): void {
		if (!disposed && pending && !isBusy()) schedule();
	}

	function dispose(): void {
		disposed = true;
		if (timer === undefined) return;
		clearTimeout(timer);
		timer = undefined;
	}

	return { schedule, flushPending, dispose };
}
