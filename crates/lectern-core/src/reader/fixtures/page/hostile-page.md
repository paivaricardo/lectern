<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Hostile page

<script>fetch('http://127.0.0.1:9/v/x')</script>

Before <img src=x onerror="fetch('http://127.0.0.1:9/v/x')"> after, and [a link](javascript:alert(1)), and
[a data link](data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==), and [a name](#createRange) and
[an id](#body).

<a href="https://example.org/ok" name="createRange" id="documentElement" onclick="x()" style="color:red">ok</a>
<form name="body"><input name="getSelection" value="x"></form>

![local file](file:///etc/passwd) ![a remote image](https://example.org/a.png) ![data](data:image/png;base64,AAAA)

<iframe src="http://127.0.0.1:9/v/x"></iframe>
<style>body{background:url(http://127.0.0.1:9/v/x)}</style>
<link rel="stylesheet" href="http://127.0.0.1:9/v/x">
<svg onload="x()"><script>x()</script></svg>

## createRange

## body

| h | h |
|---|---|
| <b onmouseover="x()">x</b> | `<script>` |

```javascript onclick=x()
document.write("</code></pre><script>x()</script>");
```

$\def\a{\a\a}\a$ and $\mathrm{x}<img src=x onerror=alert(1)>$ and $$\text{</math><script>x()</script>}$$

Done[^2], and nothing of the above ran.

[^2]: A <span style="x">note</span> with a [javascript link](javascript:x).
