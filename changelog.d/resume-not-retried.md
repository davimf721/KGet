## Fixed

### en
- **The library no longer tries again when the server did not confirm the end of a file:** `kget::builder()` took
  that error for a passing one, and the second attempt was refused at once, so the caller got a plain 403 without
  the explanation. It now ends at the first attempt with the whole message, as `KgetError::Protocol`.
- **"The server ignored the range request" is not marked as worth retrying:** the `error` event of `--jsonl` said
  `retryable: true`, although the same request gets the same answer. It now says `false`.

### pt-BR
- **A biblioteca não tenta de novo quando o servidor não confirmou o fim de um arquivo:** `kget::builder()` tomava
  esse erro por passageiro, e a segunda tentativa era recusada na hora; quem chamava recebia um 403 simples, sem a
  explicação. Agora termina na primeira tentativa, com a mensagem inteira, como `KgetError::Protocol`.
- **"O servidor ignorou o pedido de intervalo" não é mais marcado como erro a repetir:** o evento `error` do
  `--jsonl` dizia `retryable: true`, embora o mesmo pedido receba a mesma resposta. Agora diz `false`.

### es
- **La biblioteca ya no reintenta cuando el servidor no confirmó el final de un archivo:** `kget::builder()`
  tomaba ese error por pasajero, y el segundo intento era rechazado al instante; quien llamaba recibía un 403
  simple, sin la explicación. Ahora termina en el primer intento, con el mensaje entero, como
  `KgetError::Protocol`.
- **"El servidor ignoró la petición de rango" ya no se marca como error a reintentar:** el evento `error` de
  `--jsonl` decía `retryable: true`, aunque la misma petición recibe la misma respuesta. Ahora dice `false`.
