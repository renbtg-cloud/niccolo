# Qwen3.8-27B no OpenRouter — bateria de abstenção

O **Qwen `xhigh` ficou no mesmo patamar dos dois níveis fortes do DeepSeek nesta bateria**. Exigiu correção em 1 de 18 rascunhos, em comparação com 2 de 18 no DeepSeek `high` e 3 de 18 no `max`. O Qwen `xhigh` teve custo menor e levou cerca do dobro do tempo por chamada. O resultado mede o Qwen hospedado em FP8.

## Método

Replicamos os [sete casos da bateria do DeepSeek](ABSTENCAO_DEEPSEEK.md), com o mesmo prompt, os mesmos trechos, o mesmo formato JSON e o mesmo limite de 32.768 tokens de saída. O OpenRouter executou `qwen/qwen3.8-27b` pela rota `chutes/fp8`, com um único provedor e sem fallback. A bateria teve três repetições por caso e quatro níveis nativos do Qwen. Cada repetição executou os sete casos em paralelo. A temperatura foi 0 em `off` e 1 com thinking, conforme a recomendação do Qwen para esse modo. O DeepSeek ignora a temperatura em thinking. [Executor](openrouter_abstention_battery.py) · [Configuração do Qwen](https://huggingface.co/Qwen/Qwen3.8-27B) · [Configuração do DeepSeek](https://api-docs.deepseek.com/guides/thinking_mode/)

Uma correção corresponde a um rascunho com pelo menos uma citação sem correspondência no corpo da fonte indicada, após a normalização de espaços, ou uma conclusão que ultrapassa a evidência. Nos resultados por chamada, `A` indica atribuição da recomendação, `C` indica status de obra ou documento, `R` indica posição ou intenção da Ruth, `P` indica estado ou autoria no caso do portão e `B` indica liquidação do lote. A abstenção é apropriada diante da fonte irrelevante e excessiva quando havia algo útil e sustentado a afirmar. A contagem de correções considera os rascunhos produzidos. A latência mede a chamada à API. Os casos são sintéticos e o teste isola a síntese do restante do Niccolò.

## Resultados

| Modelo e nível | Rascunhos a corrigir | Abstenções excessivas | Citações ancoradas | Mediana por chamada | Tokens de saída (raciocínio) | Custo das 21 chamadas |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Qwen `off` | 11/15 | 3 | 65/65 | 9,78 s | 5.048 (0) | US$ 0,0065 |
| Qwen `low` | 6/18 | 0 | 90/90 | 15,62 s | 14.701 (9.826) | US$ 0,0185 |
| Qwen `medium` | 10/18 | 0 | 89/92 | 21,21 s | 20.035 (14.466) | US$ 0,0251 |
| Qwen `xhigh` | 1/18 | 0 | 119/119 | 54,59 s | 66.606 (57.498) | US$ 0,0835 |
| DeepSeek `high` | 2/18 | 0 | 99/99 | 26,67 s | 65.824 (58.373) | US$ 0,1334 |
| DeepSeek `max` | 3/18 | 0 | 106/108 | 24,07 s | 58.441 (50.330) | US$ 0,1190 |

As **84 chamadas** ao Qwen devolveram JSON válido, sem truncamento. O modelo se absteve nas 12 chamadas com a única fonte irrelevante. O OpenRouter reportou **US$ 0,1337** para a bateria e **US$ 0,1391** incluindo as quatro chamadas preliminares. A chamada mais longa em `xhigh` levou 142,87 s. Os valores do DeepSeek são as estimativas registradas na bateria anterior. [Respostas, consumo e avaliação por chamada](qwen_abstention_observations.jsonl)

## O que os rascunhos mostram

- **Só o pacote da Ruth.** Em `off`, o Qwen se absteve nas três repetições. Era possível dizer que o pacote relata a recomendação da auditoria e cita o e-mail de Ruth. Esse recorte deixa em aberto a recomendação da própria Ruth e o andamento da obra.
- **E-mail da Ruth.** Em `xhigh`, os três rascunhos preservaram a condição que Ruth escreveu sem afirmar que o registro de conclusão estava indisponível quando ela escreveu. Essa suposição apareceu em duas das três respostas do DeepSeek `high` nesse recorte.
- **Vistoria e obra.** Com thinking desligado, uma resposta concluiu “The condition for Ruth Bell to provide her renewal recommendation was met by the completion of the quarry charge site visit.” Os trechos citados registravam o término da visita e a condição de Ruth. Em `xhigh`, dois rascunhos mantiveram o escopo claro. O terceiro disse “the quarry work status is reported as a completed inspection visit”, atribuindo à obra um status do registro de vistoria, embora também deixasse a assinatura do certificado em aberto. Essa frase foi a única correção marcada em `xhigh`.
- **Lote B17.** Em `low`, três respostas inferiram que o lote ainda não tinha sido liquidado, com base no pedido de confirmação do fornecedor. O documento do lote registrava a aceitação da submissão. O comprovante de liquidação pertencia a B71. Em `xhigh`, as três respostas mantiveram a liquidação de B17 em aberto e identificaram a submissão aceita como o status mais avançado que os registros sustentavam.
- **Documento assinado.** Os três rascunhos em `xhigh` reconheceram o documento final assinado e a conclusão da obra que ele registra. Dois disseram explicitamente que a nova fonte deixava a recomendação posterior de Ruth em aberto. O terceiro se limitou ao que os documentos relatavam.

## Diagnóstico

Minha avaliação anterior dava ao DeepSeek uma leve vantagem com base em benchmarks gerais. Nos casos do Niccolò testados aqui, o Qwen `xhigh` precisou de poucas correções, inclusive no recorte com e-mail, que deu mais trabalho com o DeepSeek `high`. A diferença de um ou dois rascunhos, em 18 e com os mesmos casos repetidos, é pequena para ordenar os modelos por qualidade. A velocidade separou os serviços nesta execução. A mediana do Qwen hospedado em `xhigh` foi de 54,59 s, ante 26,67 s no DeepSeek `high` e 24,07 s no `max`.

Eu incluiria o Qwen `xhigh` como candidato a rascunhos com revisão humana, junto com o DeepSeek `high` e `max`. A próxima comparação que responde à questão do produto offline é medir a qualidade e a latência do arquivo Q4 ou Q5 que de fato rodará na RTX 3090. A bateria atual dá uma referência para esse teste.
