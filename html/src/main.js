import "./style.css";

const RELEASE_API = "https://api.github.com/repos/itorr/copy-voice/releases/latest";

const downloadsEl = document.getElementById("downloads");
const releaseTagEl = document.getElementById("releaseTag");
const latestReleaseEl = document.getElementById("latestRelease");

function inferPlatform(name) {
	const lower = name.toLowerCase();
	if (lower.includes("windows") || lower.endsWith(".exe") || lower.includes(".zip")) {
		return "Windows";
	}
	if (lower.includes("mac") || lower.includes("darwin") || lower.includes("apple")) {
		return "macOS";
	}
	if (lower.includes("linux") || lower.includes(".appimage") || lower.includes(".deb")) {
		return "Linux";
	}
	return "Other";
}

function formatSize(bytes) {
	if (!Number.isFinite(bytes)) {
		return "-";
	}
	const units = ["B", "KB", "MB", "GB"];
	let size = bytes;
	let unit = 0;
	while (size >= 1024 && unit < units.length - 1) {
		size /= 1024;
		unit += 1;
	}
	return `${size.toFixed(1)} ${units[unit]}`;
}

function renderAsset(asset) {
	const item = document.createElement("a");
	item.className = "download-item";
	item.href = asset.browser_download_url;
	item.target = "_blank";
	item.rel = "noreferrer";

	const platform = inferPlatform(asset.name);
	item.innerHTML = `
		<div>
			<p class="download-name">${asset.name}</p>
			<p class="download-meta">${platform} · ${formatSize(asset.size)}</p>
		</div>
		<span class="download-action">下载</span>
	`;

	return item;
}

async function loadLatestRelease() {
	try {
		const response = await fetch(RELEASE_API, {
			headers: {
				Accept: "application/vnd.github+json"
			}
		});

		if (!response.ok) {
			throw new Error(`GitHub API ${response.status}`);
		}

		const release = await response.json();
		releaseTagEl.textContent = `最新版本：${release.tag_name}`;
		latestReleaseEl.href = release.html_url;

		const assets = Array.isArray(release.assets) ? release.assets : [];
		downloadsEl.innerHTML = "";

		if (assets.length === 0) {
			downloadsEl.innerHTML = "<p class='empty'>该版本暂无附件，可前往 Release 页面查看。</p>";
			return;
		}

		assets.forEach((asset) => downloadsEl.appendChild(renderAsset(asset)));
	} catch (error) {
		releaseTagEl.textContent = "获取版本信息失败";
		downloadsEl.innerHTML = `
			<p class="empty">无法读取 GitHub Release，请稍后重试。<br/>${String(error.message || error)}</p>
		`;
	}
}

loadLatestRelease();
