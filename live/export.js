// A job snapshots the selected engine. Cancelling terminates its private Wasm instance.
export function setupExport(snapshot) {
  const get = id => document.getElementById(id);
  const dialog = get('exportDialog'), status = get('exportStatus'), meter = get('exportProgress');
  const start = get('exportStart'), close = get('exportClose'), link = get('exportDownload');
  let worker, request;

  function stop() {
    worker?.terminate();
    worker = null;
    close.textContent = 'Close';
  }
  function clear() {
    stop();
    if (link.hasAttribute('href')) URL.revokeObjectURL(link.href);
    link.removeAttribute('href');
    link.hidden = meter.hidden = true;
  }
  function fail(message) {
    stop();
    status.textContent = 'Export failed. ' + message;
    start.hidden = false;
    get('exportQuality').disabled = false;
    meter.hidden = true;
    start.textContent = 'Try again';
  }
  get('btnExport').onclick = () => {
    clear();
    request = snapshot();
    get('exportName').textContent = request.label;
    get('exportQuality').value = request.quality;
    get('exportQuality').disabled = false;
    status.textContent = 'Includes your current Workshop settings. Rendering runs locally and can take a few minutes.';
    start.hidden = false;
    start.textContent = 'Build sound pack';
    dialog.showModal();
  };
  close.onclick = () => dialog.close();
  dialog.onclose = clear;
  start.onclick = () => {
    start.hidden = true;
    close.textContent = 'Cancel';
    meter.hidden = false;
    meter.removeAttribute('value');
    status.textContent = 'Loading simulator…';
    request.quality = get('exportQuality').value;
    get('exportQuality').disabled = true;
    try {
      const job = worker = new Worker(new URL('./export-worker.js', import.meta.url), { type: 'module' });
      job.onerror = e => { if (job === worker) fail(e.message || 'Cannot start the export worker.'); };
      job.onmessage = ({ data }) => {
        if (job !== worker) return;
        if (data.error) return fail(data.error);
        if (data.progress) {
          const { done, total, label } = data.progress;
          meter.max = total; meter.value = done;
          status.textContent = label + ' · ' + (done + 1) + ' of ' + total;
          return;
        }
        stop();
        meter.hidden = true;
        link.href = URL.createObjectURL(data.archive);
        link.download = request.engine + '-rally.zip';
        link.textContent = 'Download ZIP · ' + (data.archive.size / 1048576).toFixed(1) + ' MB';
        link.hidden = false;
        status.textContent = 'Ready · ' + data.loops + ' native loops, ' + data.events.length + ' one-shots and 10 Rally compatibility loops.';
        link.focus();
      };
      job.postMessage(request);
    } catch (e) { fail(e.message); }
  };
}
