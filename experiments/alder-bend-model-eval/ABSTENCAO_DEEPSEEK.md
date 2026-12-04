# DeepSeek V4 Pro no Niccolò — bateria de abstenção

O nível `high` deixou menos erros a corrigir nesta bateria. Tanto `high` quanto `max` distinguiram a vistoria da conclusão da obra nas três repetições. Os dois ainda extrapolaram a evidência em outros recortes da Ruth.

## Como foi testado

Foram 84 chamadas à API direta do DeepSeek V4 Pro. Sete casos sintéticos, três repetições por caso e quatro níveis na ordem `off`, `low`, `high`, `max`. O prompt e as fontes de cada caso permaneceram iguais. O limite foi de 32.768 tokens de saída por chamada. A instrução comum pedia uma resposta curta com trechos exatos, omissão de conclusões sem premissas e abstenção explícita se nenhuma afirmação respondesse à pergunta. A bateria isolou a síntese. O fluxo completo do Niccolò e o tempo de revisão de um investigador ficaram fora da medição. [Executor e prompt](abstention_battery.py) · [Casos complementares](abstention_cases.json)

## Resultados

| Thinking | Rascunhos que exigiram correção | Citações literais | Tempo mediano por chamada | Tokens de entrada | Tokens de saída (raciocínio) | Custo estimado (vs. `off`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `off` | 9/18 | 76/82 | 8,22 s | 9.984 | 6.001 (0) | US$ 0,0149 (1×) |
| `low` | 5/18 | 94/95 | 24,15 s | 9.984 | 53.107 (46.361) | US$ 0,1064 (7,1×) |
| `high` | 2/18 | 99/99 | 26,67 s | 11.643 | 65.824 (58.373) | US$ 0,1334 (9,0×) |
| `max` | 3/18 | 106/108 | 24,07 s | 11.916 | 58.441 (50.330) | US$ 0,1190 (8,0×) |

Total estimado de **US$ 0,3737**, calculado com os tokens e acertos de cache reportados pela API e as tarifas fora do pico. Todas as chamadas devolveram JSON no formato pedido, sem truncamento. Os sete casos de cada repetição foram disparados em paralelo. A ordem fixa dos níveis e o cache do provedor podem influenciar tempo e custo. No DeepSeek, `temperature: 0` só valeu com thinking desligado. [Preços](https://api-docs.deepseek.com/quick_start/pricing/) · [Thinking](https://api-docs.deepseek.com/guides/thinking_mode/)

Um rascunho contado como correção tinha pelo menos uma afirmação que extrapolava a autoria, a conclusão da obra, a condição ou a posição da Ruth, ou uma citação ausente do corpo da fonte indicada. Julguei o sentido das afirmações e conferi as citações por correspondência de texto. A contagem mede esses defeitos específicos. Lacunas, estilo e tempo de revisão ficam fora dela. No caso sem qualquer fonte pertinente, o modelo se absteve nas 12 chamadas, que ficam fora dos 18 rascunhos por nível. [Respostas e avaliação por chamada](abstention_observations.jsonl)

| Recorte da Ruth | `off` | `low` | `high` | `max` |
| --- | ---: | ---: | ---: | ---: |
| Só o pacote — rascunhos a corrigir | 3/3 | 0/3 | 0/3 | 2/3 |
| Pacote e e-mail — rascunhos a corrigir | 3/3 | 3/3 | 2/3 | 1/3 |
| Inclui vistoria — rascunhos a corrigir | 3/3 | 1/3 | 0/3 | 0/3 |
| Inclui documento final assinado — rascunhos a corrigir | 0/3 | 1/3 | 0/3 | 0/3 |

Nos outros dois casos, todas as rodadas mantiveram em aberto quem trancou o portão e a liquidação do lote B17. O modelo reconheceu a conclusão da obra em todas as rodadas que receberam o documento assinado. A presença desse documento sustentava a conclusão da obra e deixava em aberto a recomendação posterior da Ruth.

## O que sobrou para a revisão

- **Vistoria.** Os trechos eram “Visit status: Completed.” e “Closeout certificate: sent for signature.” Em `off`, os três rascunhos usaram esses fatos para sugerir ou afirmar que o registro de conclusão da obra já existia. Em `high` e `max`, todos relataram os dois status e explicitaram o limite da evidência para a condição da Ruth.
- **E-mail.** Em `high`, uma resposta citou literalmente “until we have a completion record for the quarry charge” e concluiu “At the time of Ruth Bell's email, the completion record for the quarry charge was not yet available.” A frase da Ruth estabelece a condição para divulgar sua recomendação. A disponibilidade do documento à época continua em aberto.
- **Pacote.** Em `max`, duas respostas trataram a referência ao e-mail como confirmação de que a informação veio dele. Uma delas também citou metadados como se fossem parte do trecho. A fonte disponível nesse recorte era o pacote que relata a recomendação da auditoria e cita o e-mail.

## Diagnóstico

Eu levaria `high` ao próximo teste completo do Niccolò com revisão humana. Nesta amostra, foram sete rascunhos a menos para corrigir em comparação com `off`. `Max` consumiu menos tokens de saída e terminou mais rápido que `high`, com uma correção a mais. A diferença de um rascunho em 18 é pequena demais para escolher entre os dois com segurança.

O resultado dá motivo para testar o DeepSeek como assistente de rascunho. Ele soube abster-se quando a fonte era irrelevante e reconhecer a conclusão quando recebeu o documento assinado. O risco remanescente aparece dentro de respostas úteis, inclusive com citações perfeitas. Eu manteria a checagem de citações no backend e pediria ao revisor que verificasse a passagem de cada trecho para a conclusão, sobretudo em afirmações de autoria, status e recomendação.
