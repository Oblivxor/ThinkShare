# ThinkShare v1

**Made by [Oblivxor](https://github.com/Oblivxor)**

Send files from a phone or another computer to your PC over local Wi-Fi. Run ThinkShare on the receiving computer, scan its QR code, and choose your files. The sender only needs a browser.

ThinkShare runs a small Rust server. Files stay in a local folder, and transfers work without a cloud account.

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

## Send files from your phone

1. Connect the phone and computer to the same trusted Wi-Fi network.
2. In **Send**, scan the QR code with your phone camera. You can also use **Copy upload link** and open that link on the phone.
3. Tap **Choose files** and select one or more files. Uploads start immediately.
4. Open **Inbox** on the computer. Files are saved in `ThinkShare-Received`.

The upload link lets people send files. Only the computer's private dashboard can browse the inbox, create download links, or delete files.

## Send to another computer

Run ThinkShare on the receiving computer and copy its **upload link**. On the sending computer, choose **Add device**, paste the link, then select the destination before choosing or dropping files.

If you're using a browser without ThinkShare installed, open the receiving computer's upload link directly.

## Manage transfers

- **Transfers** shows progress and speed. Use **Cancel** to stop a transfer or **Retry** to start it again.
- **Inbox** lets you search, save, share, or delete a file. **Share** creates a download link for that file that expires after 15 minutes.
- **History** shows recent activity in the current browser session. Clearing history leaves the received files in place.

### Where files go

ThinkShare creates `ThinkShare-Received` in the directory where you start it. Each file can be up to **2 GiB**. Duplicate names get a number, such as `photo (1).jpg`. Use a local filesystem that supports hard links, such as ext4 or NTFS.

## If a device can't connect

- Make sure the server is still running and use the current QR code. Guest Wi-Fi may block device-to-device connections.
- Allow **TCP 8767** on your private network for transfers. **UDP 8768** is used for nearby-device discovery. You can also paste an upload link manually.
- If port 8767 is in use, close the other ThinkShare instance before starting again.
- To try ThinkShare on one computer only, run `cargo run --locked -- --local`. This disables network discovery and limits access to the local machine.

## Privacy

Use ThinkShare on a trusted network. Transfers use plain HTTP. Anyone with the upload link can send files, and anyone with a file's share link can download it until the link expires. Keep the dashboard link private and avoid exposing the server to the internet.

## License

[MIT](LICENSE)
