# Qwen `xhigh` com 290 segundos por chamada

Com 290 segundos, **43 de 45 chamadas concluíram** e **37 passaram pelas checagens da etapa**. Das 21 chamadas que haviam interrompido a análise, 16 passaram na repetição isolada.

## Método

A [bateria pelo fluxo do Niccolò](ABSTENCAO_FLUXO_NICCOLO.md) registrou 46 chamadas do Qwen que atingiram o limite de streaming de 116 segundos. Dessas, 25 eram de rascunho e 21 eram de etapas que interromperam a análise. A primeira já tinha sido repetida sozinha e terminou em 150,85 s. Esta rodada repetiu as outras **45 ocorrências**, cobrindo 30 corpos distintos.

Cada corpo foi reconstituído do código, das fontes ou do registro de invocação e conferido pelo SHA-256 original. Mantivemos Qwen3.8-27B `xhigh`, a rota Chutes FP8 do OpenRouter e o limite de 32.768 tokens de saída. O timeout passou de 116 a **290 segundos**, com até nove chamadas simultâneas. A validação roda o código do Niccolò para JSON, tipos, limites e referências da etapa, antes das operações de persistência. Os resumos medem a conclusão das chamadas individuais e o resultado dessas checagens.

## Resultado das 45 chamadas restantes

| Etapa | Repetidas | Concluídas em até 290 s | Passaram na validação | Válidas que levaram mais de 116 s |
| --- | ---: | ---: | ---: | ---: |
| Rascunho de entrada | 24 | 22 | 21 | 9 |
| Avaliar contexto | 11 | 11 | 7 | 3 |
| Checar alternativas | 6 | 6 | 5 | 1 |
| Sintetizar | 4 | 4 | 4 | 4 |
| **Total** | **45** | **43** | **37** | **17** |

Das 37 respostas aceitas, 17 precisaram de mais de 116 s e 20 ficaram dentro do limite antigo. Dois rascunhos ainda atingiram o limite de 290 s e um terceiro foi rejeitado pelo validador de rascunhos. As cinco respostas rejeitadas nas etapas de análise apontaram lacunas para fontes ausentes do conjunto congelado.

A mediana entre as chamadas concluídas foi de 104,22 s. O OpenRouter reportou US$ 0,3479 nas 43 chamadas que retornaram dados de custo.

## Exemplos

- **Vistoria da Ruth.** A síntese voltou em 162,37 s e passou pelas checagens da etapa. Separou visita concluída, certificado enviado para assinatura e conclusão da obra em aberto. Também preservou a condição que Ruth escreveu para emitir sua recomendação.
- **Variação com o mesmo corpo.** Duas ocorrências do rascunho do pacote da Ruth tinham o mesmo SHA-256. Uma terminou em 80,63 s. A outra começou a transmitir raciocínio aos 10,89 s e atingiu 290 s sem texto visível.

## Alcance do resultado

O prazo de 290 s permitiu concluir etapas que ainda estavam rodando depois de 116 s, incluindo as quatro sínteses selecionadas. Houve também respostas válidas que terminaram dentro do limite anterior nesta repetição, o que mostra variação de latência entre chamadas. As checagens validam as respostas individuais com o contexto congelado da etapa original. A taxa de sínteses publicadas com esse prazo depende de uma nova execução do fluxo completo.

[Registros das chamadas](qwen_timeout_replay_observations.jsonl), incluindo a primeira repetição feita separadamente.
