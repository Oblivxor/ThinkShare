# ThinkShare v1.1

**Made by [Oblivxor](https://github.com/Oblivxor)**

Share files between phones and computers over local Wi-Fi. Run ThinkShare on one computer, scan its QR code, and pair the devices. Each device can send files and receive them in its own inbox.

**New in v1.1** — Nearby devices appear on both screens. Pair once to send files in either direction.

## Set up

Install [Git](https://git-scm.com/downloads) and [Rust with Cargo](https://rustup.rs/) on the receiving computer. Use stable Rust 1.89 or newer.

- **Debian or Ubuntu** — Install the compiler and Git with `sudo apt install build-essential git`.
- **Windows** — Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++**, then install Rust using the default MSVC toolchain.

Open a terminal or PowerShell and run:

```sh
git clone https://github.com/Oblivxor/ThinkShare.git
cd ThinkShare
cargo run --locked -j 1
```

The first run downloads dependencies and builds the app. ThinkShare opens your browser. If it doesn't, open the **Dashboard (private)** link printed in the terminal.

Keep the terminal open while sharing. Press **Ctrl+C** to stop the server. Each restart creates new links and a new QR code.

## Pair a phone and computer

1. Connect both devices to the same trusted Wi-Fi network.
2. On the computer, open **Send**. Scan the QR code on the phone or use **Copy link** to open the same session in its browser.
3. Both screens show **Nearby devices**. Check the device label, then tap **Pair** on either screen. Both devices will show **Paired**.
4. Choose the destination, then select **Choose files**. Uploads start immediately.
5. Open **Inbox** on the receiving device. On a phone, tap **Save** to download the file.

Keep both pages open during the transfer. Devices appear automatically once they join the same ThinkShare session. A phone browser needs the QR code or link to join.

## Send to another computer

Open the same session on another device and pair it in **Nearby devices**. If the other computer runs its own ThinkShare server, use **Add device** and paste the link from that computer.

## Manage transfers

- **Transfers** shows progress and speed. Use **Cancel** to stop a transfer or **Retry** to start it again.
- **Inbox** lets you search and save files. On the host, you can also delete files or use **Share** to create a download link that expires after 15 minutes.
- **History** shows recent activity in the current browser session. Clearing history leaves the received files in place.

### Where files go

The host saves received files in `ThinkShare-Received` in the directory where you start it. Files sent to a browser stay temporarily on the host. Save them before the server stops or the browser session expires after an hour of inactivity. Each file can be up to **2 GiB**. On the host, duplicate names get a number, such as `photo (1).jpg`. Use a local filesystem that supports hard links, such as ext4 or NTFS.

## If a device can't connect

- Make sure the server is still running and use the current QR code. Guest Wi-Fi may block device-to-device connections.
- Allow **TCP 8767** on your private network for transfers. **UDP 8768** is used for nearby-device discovery. You can also paste an upload link manually.
- If port 8767 is in use, close the other ThinkShare instance before starting again.
- To try ThinkShare on one computer only, run `cargo run --locked -- --local`. This disables network discovery and limits access to the local machine.

## Privacy

Use ThinkShare on a trusted network. Transfers use plain HTTP. Anyone with the pairing link can join the session, see device labels and send files. Each browser has its own inbox. Only the host dashboard can manage the host inbox. Anyone with a file's share link can download it until the link expires. Keep the dashboard link private and avoid exposing the server to the internet.

## License

[MIT](LICENSE)
