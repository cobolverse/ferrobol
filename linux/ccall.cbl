       IDENTIFICATION DIVISION.
       PROGRAM-ID. CCALL.
      * CALL of C functions in the C library, as cobc -fstatic-call
      * does it: BY VALUE passes the item's integer value, BY REFERENCE
      * the address of its bytes, RETURNING takes the C int result.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 K-AF-INET              BINARY-LONG VALUE 2.
       01 K-LEN                  BINARY-LONG VALUE 16.
       01 ADDR-TEXT              PIC X(16)
              VALUE X"3139322E3136382E31302E32303000".
       01 ADDR-BIN.
          05 OCTET               BINARY-CHAR UNSIGNED OCCURS 4.
       01 BACK-TEXT              PIC X(16) VALUE ALL "*".
       01 RC                     BINARY-LONG.
       01 N                      BINARY-LONG VALUE -42.
       01 BIG                    BINARY-DOUBLE.
       01 BIG-SHOWN              PIC S9(12).
       01 FILL-CHAR              BINARY-LONG VALUE 45.
       01 FILL-LEN               BINARY-LONG VALUE 3.
       01 LINE-TEXT              PIC X(10) VALUE "abcdefghij".
       01 I                      PIC 9.
       PROCEDURE DIVISION.
           CALL "inet_pton" USING BY VALUE K-AF-INET
                BY REFERENCE ADDR-TEXT BY REFERENCE ADDR-BIN
                RETURNING RC
           DISPLAY "inet_pton " RC
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 4
               DISPLAY "octet " I " " OCTET(I)
           END-PERFORM
           MOVE 7 TO OCTET(4)
           CALL "inet_ntop" USING BY VALUE K-AF-INET
                BY REFERENCE ADDR-BIN BY REFERENCE BACK-TEXT
                BY VALUE K-LEN
           END-CALL
           DISPLAY "inet_ntop [" BACK-TEXT(1:12) "]"
           CALL "abs" USING BY VALUE N RETURNING RC
           DISPLAY "abs " RC
           CALL "labs" USING BY VALUE -9000000000 RETURNING BIG
           MOVE BIG TO BIG-SHOWN
           DISPLAY "labs " BIG-SHOWN
           CALL "memset" USING BY REFERENCE LINE-TEXT(4:FILL-LEN)
                BY VALUE FILL-CHAR BY VALUE FILL-LEN
           END-CALL
           DISPLAY "memset [" LINE-TEXT "]"
           MOVE 0 TO RETURN-CODE
           CALL "toupper" USING BY VALUE 97
           DISPLAY "toupper " RETURN-CODE
           MOVE 0 TO RETURN-CODE
           STOP RUN.
