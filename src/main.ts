// Beam frontend — pick a file to send (get an address), or enter an address to
// receive. All the networking lives in Rust; this is the calm surface over it.

import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import { open } from "@tauri-apps/plugin-dialog"

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T

// ---- tab switching -------------------------------------------------------
const panels = { send: $("panel-send"), receive: $("panel-receive") }
function showTab(which: "send" | "receive") {
  $("tab-send").classList.toggle("active", which === "send")
  $("tab-receive").classList.toggle("active", which === "receive")
  panels.send.classList.toggle("hidden", which !== "send")
  panels.receive.classList.toggle("hidden", which !== "receive")
  hideStatus()
}
$("tab-send").onclick = () => showTab("send")
$("tab-receive").onclick = () => showTab("receive")

// ---- status / progress ---------------------------------------------------
function setStatus(line: string, sub = "") {
  $("status").classList.remove("hidden")
  $("status-line").textContent = line
  $("status-sub").textContent = sub
}
function hideStatus() { $("status").classList.add("hidden"); setProgress(0) }
function setProgress(frac: number) {
  ;($("bar-fill") as HTMLElement).style.width = `${Math.round(frac * 100)}%`
}
function fmtBytes(n: number): string {
  if (n < 1024) return `${n} B`
  const u = ["KB", "MB", "GB", "TB"]
  let i = -1
  do { n /= 1024; i++ } while (n >= 1024 && i < u.length - 1)
  return `${n.toFixed(1)} ${u[i]}`
}

// ---- SEND ----------------------------------------------------------------
$("pick").onclick = async () => {
  const path = await open({ multiple: false, title: "Choose a file to send" })
  if (!path || typeof path !== "string") return
  try {
    const offer = await invoke<{ code: string; address: string }>("start_send", { path })
    const name = path.split(/[\\/]/).pop() || "file"
    $("offer-file").textContent = `Sending  ${name}`
    $("offer-address").textContent = offer.address
    $("offer").classList.remove("hidden")
    setStatus("Waiting for the other machine to connect…",
      "give them the address above — they enter it in Receive.")
  } catch (e) {
    setStatus("Couldn't start sending", String(e))
  }
}
$("copy-address").onclick = async () => {
  const addr = $("offer-address").textContent || ""
  try { await navigator.clipboard.writeText(addr) } catch {}
  const b = $("copy-address"); const t = b.textContent
  b.textContent = "Copied ✓"; setTimeout(() => (b.textContent = t), 1400)
}

// ---- RECEIVE -------------------------------------------------------------
let outDir = ""
;(async () => {
  try { outDir = await invoke<string>("default_out_dir"); ($("in-folder") as HTMLInputElement).value = outDir } catch {}
})()
$("pick-folder").onclick = async () => {
  const dir = await open({ directory: true, title: "Where should received files go?" })
  if (dir && typeof dir === "string") { outDir = dir; ($("in-folder") as HTMLInputElement).value = dir }
}
$("receive").onclick = async () => {
  const address = ($("in-address") as HTMLInputElement).value.trim()
  if (!address) { setStatus("Enter the sender's address first"); return }
  try {
    await invoke("start_receive", { address, outDir })
    setStatus("Connecting…", address)
  } catch (e) {
    setStatus("Couldn't start receiving", String(e))
  }
}

// ---- live events from Rust ----------------------------------------------
listen<[number, number]>("beam://progress", (e) => {
  const [done, total] = e.payload
  setProgress(total ? done / total : 0)
  setStatus("Transferring…", `${fmtBytes(done)} of ${fmtBytes(total)}`)
})
listen<{ name: string; size: number }>("beam://incoming", (e) => {
  setStatus(`Receiving ${e.payload.name}`, fmtBytes(e.payload.size))
})
listen<string>("beam://done", (e) => {
  setProgress(1)
  const where = e.payload && e.payload !== "sent" ? `saved to ${e.payload}` : "the other machine has it."
  setStatus("Done ✓", where)
})
listen<string>("beam://error", (e) => {
  setStatus("Transfer failed", e.payload)
})

// ---- misc ----------------------------------------------------------------
$("year").textContent = String(new Date().getFullYear())
