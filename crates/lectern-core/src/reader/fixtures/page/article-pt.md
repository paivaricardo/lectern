<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# A mesa de nogueira

*Como um móvel simples ensina a medir duas vezes antes de cortar.*

Na oficina do meu avô havia uma **mesa de nogueira** que nunca teve verniz. Ele dizia que
a madeira "respira", e que quem a fecha demais acaba com [uma peça rachada](https://example.org/oficina?parte=1&ordem=2)
na primeira estação seca[^1]. Veja também a seção [Medidas](#medidas) e o [rodapé do texto](#nao-existe).

![A mesa na oficina, em 1974](https://example.org/imagens/mesa.png)

## Medidas

A fórmula que ele usava para a dilatação de uma tábua, $\Delta L = \alpha L_0 \Delta T$, cabe num bolso. Para a
folga entre as tábuas:

$$
g = \frac{L_0 \cdot \alpha \cdot \Delta T}{n}
$$

| Peça | Largura (cm) | Observação |
| :--- | :---: | ---: |
| Tampo | 90 | nogueira maciça |
| Pés | 7 | **quatro** |
| Travessa | 12 | `encaixe` em cauda de andorinha |

> Medir duas vezes, cortar uma.

1. Aplainar as faces.
2. Marcar o encaixe.
3. Cortar com serrote fino.

- ferramentas: plaina, serrote, formão
- tempo: um fim de semana

```rust
fn folga(largura: f64, coeficiente: f64, variacao: f64) -> f64 {
    // A madeira respira.
    largura * coeficiente * variacao
}
```

Texto com <b onclick="x()">tags que não são nossas</b> e um <script>alert(1)</script> que vira texto.

[^1]: A nogueira se move mais no sentido da largura do que no do comprimento.
